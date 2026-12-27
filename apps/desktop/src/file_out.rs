//! Files in the chat (ADR-0047), the app's side: the `file_create` tool a run offers, and the
//! Download button of a file card.
//!
//! A file is its stored call. The document is the call's argument, kept with the assistant
//! message, so no file is written when the model calls the tool; the call is only checked, and
//! the file is built again from the stored call each time the person presses Download. The
//! window never sends a document, only which call: the engine reads it from the message.
//! The save dialog is the app's own, the name goes through the same rules as every save, and
//! the page or the model never sees a path.

use crate::artifact_files::{save_name, write_marked};
use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_agent::ToolOutput;
use dn_artifacts::file_out;
use dn_core::Id;
use dn_core::chat::{ToolCall, ToolSpec};
use serde::Serialize;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

/// The tool name and capability id, for the places that list the app's own tools.
pub use file_out::{CAPABILITY_ID, TOOL_NAME};

/// What a run needs to offer and run `file_create`.
pub struct FileTools {
    pub state: Arc<AppState>,
    pub conversation_id: Id,
    /// Files this run has made so far (the limit is per answer).
    pub made: AtomicUsize,
}

/// Whether a run offers `file_create`: the model calls tools, the agent's manifest allows it,
/// and the chat's skill, if it narrows the tools, allows it.
pub fn offered(
    state: &AppState,
    mode: crate::artifacts::ArtifactMode,
    skill: Option<&crate::skills::Skill>,
) -> bool {
    mode == crate::artifacts::ArtifactMode::Tools
        && state.agent.manifest.allows_tool(CAPABILITY_ID)
        && skill.is_none_or(|s| s.allows(CAPABILITY_ID))
}

pub fn tool_spec() -> ToolSpec {
    file_out::tool_spec()
}

/// The key two calls share when they are versions of one file: the name and type, compared
/// without case (a file system may not tell `Budget` from `budget`).
fn key(c: &file_out::FileCall) -> String {
    c.file_name().to_lowercase()
}

/// The stored files of a chat: how many in all, and how many carry `name`'s key.
fn counts(
    db: &dn_store::Connection,
    conversation_id: Id,
    wanted: &str,
) -> Result<(usize, usize), String> {
    let messages = dn_store::chat::list_messages(db, conversation_id).map_err(|e| e.to_string())?;
    let (mut all, mut same) = (0, 0);
    for call in messages
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .filter(|c| c.name == TOOL_NAME)
    {
        if let Ok(f) = file_out::parse_call(&call.arguments) {
            all += 1;
            if key(&f) == wanted {
                same += 1;
            }
        }
    }
    Ok((all, same))
}

impl FileTools {
    /// Checks one call. Nothing is written: the card is drawn from the stored call.
    pub async fn execute(&self, call: &ToolCall) -> ToolOutput {
        let parsed = match file_out::parse_call(&call.arguments) {
            Ok(p) => p,
            Err(e) => return ToolOutput::error(e),
        };
        // The same name rules as every save; the extension is ours.
        if save_name(&parsed.file_name()).is_err() {
            return ToolOutput::error(format!(
                "The file name isn't allowed. Use letters, digits, spaces and - _ . ( ) only, \
                 no leading or trailing dot or space, and no more than {} characters.",
                file_out::MAX_STEM_CHARS
            ));
        }
        if self.made.load(Ordering::SeqCst) >= file_out::MAX_PER_ANSWER {
            return ToolOutput::error(format!(
                "An answer makes at most {} files. Tell the person which ones are left to ask for.",
                file_out::MAX_PER_ANSWER
            ));
        }
        let state = Arc::clone(&self.state);
        let conversation_id = self.conversation_id;
        let wanted = key(&parsed);
        let stored = tauri::async_runtime::spawn_blocking(move || {
            let db = state.db().map_err(|e| e.message)?;
            counts(&db, conversation_id, &wanted)
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r);
        let (all, same) = match stored {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("file_create: counting a chat's files failed: {e}");
                return ToolOutput::error("The file couldn't be made. Try again.");
            }
        };
        let made = self.made.load(Ordering::SeqCst);
        if all + made >= file_out::MAX_PER_CHAT {
            return ToolOutput::error(format!(
                "This chat already holds {} files, the most there can be. Say so to the person.",
                file_out::MAX_PER_CHAT
            ));
        }
        if same >= file_out::MAX_VERSIONS {
            return ToolOutput::error(format!(
                "This file already has {} versions, the most there can be. Use another name.",
                file_out::MAX_VERSIONS
            ));
        }
        self.made.fetch_add(1, Ordering::SeqCst);
        ToolOutput::text(file_out::reply(&parsed))
    }
}

/// What the window learns from a Download.
#[derive(Debug, Serialize)]
pub struct DownloadResult {
    /// `saved`, `cancelled`, or `confirm` (the file holds data read from a service: say so
    /// and ask again with `confirmed`).
    pub status: &'static str,
    /// For `confirm`: the services the file's content came from.
    pub services: Vec<String>,
    /// A name was changed to be safe.
    pub made_safe: bool,
}

type AppStateRef<'a> = tauri::State<'a, Arc<AppState>>;

/// The file a stored call makes, its name and what must be confirmed first. The call is read
/// from the stored message, never from the window.
fn plan(
    db: &dn_store::Connection,
    settings: &crate::settings::Settings,
    conversation_id: Id,
    message_id: Id,
    call_id: &str,
) -> IpcResult<(String, Vec<u8>, bool, Vec<String>)> {
    let gone = || IpcError::new("not_found", "This file is no longer here.".to_string());
    let m = dn_store::chat::get_message(db, message_id).map_err(|_| gone())?;
    if m.conversation_id != conversation_id || m.redacted {
        return Err(gone());
    }
    let call = m
        .tool_calls
        .iter()
        .find(|c| c.id == call_id && c.name == TOOL_NAME)
        .ok_or_else(gone)?;
    let parsed = file_out::parse_call(&call.arguments).map_err(|_| gone())?;
    let name = save_name(&parsed.file_name())
        .map_err(|_| IpcError::new("failed", "This file's name can't be saved."))?;
    let services = m
        .origins
        .iter()
        .map(|(o, _)| crate::origins::service_name(settings, o))
        .collect();
    let built = file_out::build(&parsed);
    Ok((name.name, built.bytes, name.made_safe, services))
}

/// Download: builds the file of a stored `file_create` call and saves it where the person
/// picks. A file made from data read from a service asks first (ADR-0022 via ADR-0047 §4).
#[tauri::command]
pub async fn download_file(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    conversation_id: Id,
    message_id: Id,
    call_id: String,
    confirmed: bool,
) -> IpcResult<DownloadResult> {
    let (name, bytes, made_safe, services) = crate::commands::blocking(&state, move |s| {
        let db = s.db()?;
        let settings = s.settings()?;
        plan(&db, &settings, conversation_id, message_id, &call_id)
    })
    .await?;
    if !services.is_empty() && !confirmed {
        return Ok(DownloadResult {
            status: "confirm",
            services,
            made_safe,
        });
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut d = app.dialog().file().set_file_name(&name);
    if let Some(w) = app.get_webview_window("main") {
        d = d.set_parent(&w);
    }
    d.save_file(move |p| {
        let _ = tx.send(p);
    });
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(DownloadResult {
            status: "cancelled",
            services: Vec::new(),
            made_safe,
        });
    };
    // The person typed the final name in the dialog: it is theirs.
    tauri::async_runtime::spawn_blocking(move || {
        write_marked(&path, &bytes).map_err(|e| {
            tracing::warn!("file download failed: {}", e.message);
            IpcError::new("failed", "Couldn't save the file there.")
        })
    })
    .await
    .map_err(|_| IpcError::new("failed", "Something went wrong. Try again."))??;
    Ok(DownloadResult {
        status: "saved",
        services: Vec::new(),
        made_safe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::chat::Role;
    use dn_store::chat::{self as store, MessageOutcome, MessageStatus, NewMessage};
    use serde_json::json;

    fn call(id: &str, stem: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: TOOL_NAME.into(),
            arguments: json!({"type": "csv", "name": stem, "document": {"columns": ["A"], "rows": [["x"]]}}),
        }
    }

    fn said(o: &ToolOutput) -> String {
        o.content
            .iter()
            .filter_map(|p| match p {
                dn_core::chat::ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// An assistant message in `conv` that made `calls`.
    fn answer(st: &AppState, conv: Id, calls: Vec<ToolCall>) -> Id {
        let db = st.db().unwrap();
        let mut m = NewMessage::user_text("");
        m.role = Role::Assistant;
        m.content = vec![];
        m.status = MessageStatus::Streaming;
        let m = store::add_message(&db, conv, m).unwrap();
        store::finish_message(
            &db,
            m.id,
            MessageOutcome {
                content: vec![],
                tool_calls: calls,
                status: MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![],
                search_suggestions: None,
            },
        )
        .unwrap();
        m.id
    }

    fn tools(st: &Arc<AppState>, conv: Id) -> FileTools {
        FileTools {
            state: Arc::clone(st),
            conversation_id: conv,
            made: Default::default(),
        }
    }

    #[test]
    fn two_names_that_differ_in_case_are_one_file() {
        let a = file_out::parse_call(&call("1", "Budget").arguments).unwrap();
        let b = file_out::parse_call(&call("2", "budget").arguments).unwrap();
        assert_eq!(key(&a), key(&b));
    }

    #[test]
    fn a_name_the_save_rules_refuse_is_refused_before_anything_is_made() {
        let bad = file_out::parse_call(&call("1", "a/b").arguments).unwrap();
        assert!(save_name(&bad.file_name()).is_err());
        let con = file_out::parse_call(&call("1", "CON").arguments).unwrap();
        assert!(save_name(&con.file_name()).is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_good_call_is_accepted_and_writes_nothing() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let conv = st.create_conversation().unwrap();
        let out = tools(&st, conv.id).execute(&call("1", "Budget")).await;
        assert!(!out.is_error, "{out:?}");
        assert!(said(&out).contains("Budget.csv"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_bad_name_or_document_is_a_tool_error_for_the_model() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let conv = st.create_conversation().unwrap();
        let t = tools(&st, conv.id);
        assert!(t.execute(&call("1", "CON")).await.is_error);
        let mut c = call("2", "Budget");
        c.arguments["type"] = json!("xlsx");
        let out = t.execute(&c).await;
        assert!(out.is_error && said(&out).contains("csv"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_makes_at_most_five_files() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let conv = st.create_conversation().unwrap();
        let t = tools(&st, conv.id);
        for i in 0..file_out::MAX_PER_ANSWER {
            assert!(!t.execute(&call("c", &format!("f{i}"))).await.is_error);
        }
        let out = t.execute(&call("c", "one more")).await;
        assert!(out.is_error && said(&out).contains("at most 5"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_chat_holds_fifty_files_and_twenty_versions_of_one_name() {
        let st = Arc::new(AppState::in_memory().unwrap());
        let conv = st.create_conversation().unwrap();
        let versions: Vec<_> = (0..file_out::MAX_VERSIONS)
            .map(|i| call(&format!("v{i}"), "Budget"))
            .collect();
        answer(&st, conv.id, versions);
        let out = tools(&st, conv.id).execute(&call("n", "budget")).await;
        assert!(
            out.is_error && said(&out).contains("20 versions"),
            "{out:?}"
        );
        assert!(
            !tools(&st, conv.id)
                .execute(&call("n", "Another"))
                .await
                .is_error
        );
        let many: Vec<_> = (0..file_out::MAX_PER_CHAT)
            .map(|i| call(&format!("m{i}"), &format!("file {i}")))
            .collect();
        let full = st.create_conversation().unwrap();
        answer(&st, full.id, many);
        let out = tools(&st, full.id).execute(&call("n", "fresh")).await;
        assert!(out.is_error && said(&out).contains("50 files"), "{out:?}");
    }

    #[test]
    fn download_reads_the_stored_call_and_refuses_another_chat_or_a_redacted_message() {
        let st = AppState::in_memory().unwrap();
        let settings = st.settings().unwrap();
        let conv = st.create_conversation().unwrap();
        let other = st.create_conversation().unwrap();
        let id = answer(&st, conv.id, vec![call("k1", "Budget")]);
        let db = st.db().unwrap();
        let (name, bytes, safe, services) = plan(&db, &settings, conv.id, id, "k1").unwrap();
        assert_eq!(name, "Budget.csv");
        assert!(!safe && services.is_empty());
        assert!(bytes.starts_with("\u{feff}A\r\nx".as_bytes()));
        // Not this chat's, not a call of this message, not a file call.
        assert_eq!(
            plan(&db, &settings, other.id, id, "k1").unwrap_err().code,
            "not_found"
        );
        assert_eq!(
            plan(&db, &settings, conv.id, id, "zz").unwrap_err().code,
            "not_found"
        );
    }

    #[test]
    fn a_stored_call_that_no_longer_reads_is_no_longer_here() {
        let st = AppState::in_memory().unwrap();
        let settings = st.settings().unwrap();
        let conv = st.create_conversation().unwrap();
        let mut c = call("k1", "Budget");
        c.arguments = json!({"redacted": true});
        let id = answer(&st, conv.id, vec![c]);
        let db = st.db().unwrap();
        let e = plan(&db, &settings, conv.id, id, "k1").unwrap_err();
        assert_eq!(
            (e.code, e.message),
            ("not_found", "This file is no longer here.".to_string())
        );
    }
}
