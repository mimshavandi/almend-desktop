//! `search_chats` in a chat (ADR-0020 §4.2, #346): the model searches the person's earlier
//! chats, through [`dn_memory::chats`], which decides which chats this one may see.
//!
//! - **Offered** only when the agent manifest allows [`CAPABILITY_ID`] and
//!   [`dn_memory::chats::offered`] says so (not in an incognito chat, not with memory off).
//!   A call that arrives while the tool isn't offered is refused, never run.
//! - **Results** always go back through [`dn_memory::chats::render`]: quoted, untrusted
//!   blocks with each chat's title, date and id.
//! - Read-only; it needs no approval.

use crate::state::AppState;
use dn_agent::ToolOutput;
use dn_core::Id;
use dn_core::chat::{ToolCall, ToolSpec};
use dn_knowledge::QueryVector;
use dn_memory::chats;
use std::sync::Arc;

pub use chats::TOOL_NAME;
/// The capability an agent manifest names to allow the tool.
pub const CAPABILITY_ID: &str = "memory.search_chats";

/// What the model and the person are told when the search model isn't downloaded: it can be
/// downloaded from Settings › Models › On this device.
pub const SEARCH_MODEL_NEEDED: &str = "Earlier chats can't be searched yet: searching them needs \
     the search model, which isn't downloaded. Tell the person to download \"Nomic Embed Text v2 \
     MoE\" in Settings › Models › On this device (371 MB, once).";

pub struct ChatSearch {
    pub state: Arc<AppState>,
    pub conversation_id: Id,
}

impl ChatSearch {
    /// The tool, when this chat is offered it now.
    pub fn specs(&self) -> Vec<ToolSpec> {
        if self.offered() {
            vec![chats::tool_spec()]
        } else {
            Vec::new()
        }
    }

    fn offered(&self) -> bool {
        if !self.state.agent.manifest.allows_tool(CAPABILITY_ID) {
            return false;
        }
        let Ok(db) = self.state.db() else {
            return false;
        };
        dn_store::chat::get_conversation(&db, self.conversation_id)
            .ok()
            .is_some_and(|c| chats::offered(&db, &c).unwrap_or(false))
    }

    pub async fn execute(&self, call: &ToolCall) -> ToolOutput {
        self.execute_with(call, crate::knowledge::query_vector)
            .await
    }

    /// [`Self::execute`] with the way the question is embedded given (tests give a stand-in for
    /// the search model, which isn't there in a unit test).
    async fn execute_with(
        &self,
        call: &ToolCall,
        embed: impl FnOnce(&AppState, &str) -> Result<Option<QueryVector>, String> + Send + 'static,
    ) -> ToolOutput {
        let query = match call.arguments.get("query").and_then(|q| q.as_str()) {
            Some(q) if !q.trim().is_empty() => q.to_owned(),
            _ => return ToolOutput::error("search_chats needs a `query`: what to look for."),
        };
        let state = Arc::clone(&self.state);
        let conversation_id = self.conversation_id;
        let r = tauri::async_runtime::spawn_blocking(move || {
            // Checked here, at the call: the chat could have changed since the offer.
            {
                let db = state.db().map_err(|e| e.message)?;
                let asking = dn_store::chat::get_conversation(&db, conversation_id)
                    .map_err(|e| e.to_string())?;
                if !chats::offered(&db, &asking).map_err(|e| e.to_string())? {
                    return Err("Searching earlier chats isn't available in this chat.".to_owned());
                }
            }
            // The question's embedding, made without holding the database (#519: hybrid
            // finds what the person paraphrases). Earlier chats are searched with the search
            // model or not at all: no keyword stand-in (#1667).
            let qv = embed(&state, &query)
                .map_err(|e| {
                    tracing::warn!("search_chats: {e}");
                    "Earlier chats couldn't be searched: the search model failed to run. Try \
                     again."
                        .to_owned()
                })?
                .ok_or_else(|| SEARCH_MODEL_NEEDED.to_owned())?;
            let db = state.db().map_err(|e| e.message)?;
            // Read again: what may be searched is decided by the chat as it is now.
            let asking = dn_store::chat::get_conversation(&db, conversation_id)
                .map_err(|e| e.to_string())?;
            let found =
                chats::search(&db, &asking, &query, Some(&qv)).map_err(|e| e.to_string())?;
            // A found chat that read outside content (a document, a tool's result) passes
            // those reads on: its text is now in this chat too (ADR-0033 §3.5).
            if let Some(exec) = &state.executor {
                let scope = format!("conv:{conversation_id}");
                for f in &found {
                    let from = format!("conv:{}", f.conversation_id);
                    if let Ok(id) = serde_json::from_value::<Id>(serde_json::Value::String(
                        f.conversation_id.clone(),
                    )) {
                        for name in
                            crate::chat_files::document_names(&db, id).map_err(|e| e.to_string())?
                        {
                            exec.note_document_read(&from, &name);
                        }
                    }
                    let read = exec.carry_reads(&from, &scope).map_err(|e| {
                        format!(
                            "Earlier chats couldn't be searched: what they read is unknown ({e})."
                        )
                    })?;
                    if read {
                        exec.remember_read_text(&scope, &f.excerpt);
                    }
                }
            }
            // What was found carries where it came from (ADR-0022): the run inherits it.
            let origins = found
                .iter()
                .fold(dn_core::origin::Origins::new(), |a, f| a.union(&f.origins));
            Ok((chats::render(&found, iso_date), origins))
        })
        .await;
        match r {
            Ok(Ok((text, origins))) => ToolOutput::text(text).with_origins(origins),
            Ok(Err(e)) => ToolOutput::error(e),
            Err(e) => {
                tracing::warn!("search_chats failed: {e}");
                ToolOutput::error("Earlier chats couldn't be searched.")
            }
        }
    }
}

#[cfg(test)]
fn summary_text(out: &ToolOutput) -> String {
    out.content
        .iter()
        .filter_map(|p| match p {
            dn_core::chat::ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// `YYYY-MM-DD` (UTC) for a time in milliseconds since 1970.
fn iso_date(ms: i64) -> String {
    // Days to a civil date (Howard Hinnant's algorithm).
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_iso_in_utc() {
        assert_eq!(iso_date(0), "1970-01-01");
        assert_eq!(iso_date(1_795_887_021_000), "2026-11-28");
        assert_eq!(iso_date(951_782_400_000), "2000-02-29");
        assert_eq!(iso_date(-86_400_000), "1969-12-31");
    }
}

#[cfg(test)]
mod offer_tests {
    use super::*;
    use dn_store::chat::{self as store, NewMessage};

    fn state(allow: bool) -> Arc<AppState> {
        let mut s = AppState::in_memory().unwrap();
        s.agent = crate::agent::Agent::load(crate::agent::skills_dir(None).as_deref());
        if allow {
            s.agent.manifest.tools.push(CAPABILITY_ID.into());
        }
        Arc::new(s)
    }

    fn chat(st: &AppState, title: &str, incognito: bool, text: &str) -> Id {
        let db = st.db().unwrap();
        let c = store::create_conversation_with(&db, title, None, incognito).unwrap();
        store::add_message(&db, c.id, NewMessage::user_text(text)).unwrap();
        chats::index_chat(&db, c.id, None, &|_| false).unwrap();
        c.id
    }

    /// Stands in for the search model, which a unit test doesn't have: a vector no chat has.
    fn standin(_: &AppState, _: &str) -> Result<Option<QueryVector>, String> {
        Ok(Some(QueryVector {
            model_id: "local:test".into(),
            values: vec![1.0, 0.0],
        }))
    }

    /// Whether a search from `asking` finds chat `c` with `query`, after indexing `c` again.
    fn finds(st: &AppState, asking: Id, c: Id, query: &str) -> bool {
        let db = st.db().unwrap();
        chats::index_chat(&db, c, None, &|_| false).unwrap();
        let asking = store::get_conversation(&db, asking).unwrap();
        let v = standin(st, query).unwrap();
        chats::search(&db, &asking, query, v.as_ref())
            .unwrap()
            .iter()
            .any(|f| f.conversation_id == c.to_string())
    }

    fn answer(db: &rusqlite::Connection, c: Id, text: &str) -> store::StoredMessage {
        let a = store::add_message(db, c, NewMessage::assistant_placeholder(None)).unwrap();
        store::finish_message(
            db,
            a.id,
            store::MessageOutcome {
                content: vec![dn_core::chat::ContentPart::Text { text: text.into() }],
                tool_calls: vec![],
                status: store::MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![],
                search_suggestions: None,
            },
        )
        .unwrap();
        store::get_message(db, a.id).unwrap()
    }

    /// #1738, with versions on: what an edit or Regenerate hid isn't found once the chat is
    /// indexed again, and what replaced it is.
    #[test]
    fn with_versions_on_a_hidden_version_leaves_the_index_and_its_replacement_joins() {
        let st = state(true);
        let asking = chat(&st, "Today", false, "hi");
        let (c, q, a) = {
            let db = st.db().unwrap();
            store::set_versions_on(&db, true).unwrap();
            let c = store::create_conversation(&db, "Travel").unwrap().id;
            let q = store::add_message(&db, c, NewMessage::user_text("I live in Lisbon.")).unwrap();
            let a = answer(&db, c, "Noted: your dentist is on Friday.");
            (c, q, a)
        };
        assert!(finds(&st, asking, c, "Lisbon") && finds(&st, asking, c, "dentist"));
        // Regenerate: a new version of the answer.
        {
            let db = st.db().unwrap();
            let again =
                store::edit_message(&db, c, a.id, NewMessage::assistant_placeholder(None)).unwrap();
            store::finish_message(
                &db,
                again.id,
                store::MessageOutcome {
                    content: vec![dn_core::chat::ContentPart::Text {
                        text: "Noted: your physio is on Monday.".into(),
                    }],
                    tool_calls: vec![],
                    status: store::MessageStatus::Complete,
                    finish_reason: None,
                    error: None,
                    web_citations: vec![],
                    search_suggestions: None,
                },
            )
            .unwrap();
        }
        assert!(!finds(&st, asking, c, "dentist"));
        assert!(finds(&st, asking, c, "physio"));
        // An edit: a new version of the question.
        {
            let db = st.db().unwrap();
            store::edit_message(&db, c, q.id, NewMessage::user_text("I live in Porto.")).unwrap();
        }
        assert!(!finds(&st, asking, c, "Lisbon"));
        assert!(finds(&st, asking, c, "Porto"));
        // Back to the first version: found again.
        {
            let db = st.db().unwrap();
            store::choose_version(&db, c, q.id).unwrap();
        }
        assert!(finds(&st, asking, c, "Lisbon"));
    }

    #[test]
    fn a_redacted_message_stays_out_of_the_index() {
        use dn_core::origin::{OriginId, Origins};
        let st = state(true);
        let asking = chat(&st, "Today", false, "hi");
        let gmail = OriginId::new("mcp:gmail").unwrap();
        let c = {
            let db = st.db().unwrap();
            let c = store::create_conversation(&db, "Mail").unwrap().id;
            let stamp = dn_store::retention::stamp(&db, &gmail).unwrap();
            store::add_message(
                &db,
                c,
                NewMessage::user_text("The flight leaves from Hamburg.")
                    .with_origins(Origins::one(gmail.clone(), stamp)),
            )
            .unwrap();
            c
        };
        assert!(finds(&st, asking, c, "Hamburg"));
        {
            let mut db = st.db().unwrap();
            dn_store::retention::revoke_and_remove(&mut db, &gmail, crate::origins::REMOVERS)
                .unwrap();
        }
        assert!(!finds(&st, asking, c, "Hamburg"));
    }

    fn call(query: &str) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: TOOL_NAME.into(),
            arguments: serde_json::json!({ "query": query }),
        }
    }

    /// No keyword stand-in: without the search model the tool fails, and says what to do.
    #[tokio::test(flavor = "multi_thread")]
    async fn without_the_search_model_the_search_fails_and_says_why() {
        let st = state(true);
        chat(&st, "Dentist", false, "Dentist in Lisbon on Friday");
        let asking = chat(&st, "Today", false, "hi");
        let t = ChatSearch {
            state: st,
            conversation_id: asking,
        };
        // The real path: the search model isn't downloaded in a unit test.
        let out = t.execute(&call("dentist")).await;
        assert!(out.is_error);
        let text = summary_text(&out);
        assert_eq!(text, SEARCH_MODEL_NEEDED);
        assert!(text.contains("search model") && text.contains("Settings › Models"));
        // A model that is there but fails to run is another error, and doesn't send the
        // person to download it.
        let failed = t
            .execute_with(&call("dentist"), |_, _| Err("boom".into()))
            .await;
        assert!(failed.is_error);
        assert!(summary_text(&failed).contains("failed to run"));
        assert!(!summary_text(&failed).contains("Settings"));
    }

    #[test]
    fn the_shipped_assistant_offers_it_but_not_in_an_incognito_chat() {
        let st = state(false);
        assert!(st.agent.manifest.allows_tool(CAPABILITY_ID));
        let conv = chat(&st, "a", false, "x");
        let secret = chat(&st, "b", true, "y");
        let offered = |conversation_id| {
            ChatSearch {
                state: Arc::clone(&st),
                conversation_id,
            }
            .specs()
            .len()
        };
        assert_eq!(offered(conv), 1);
        assert_eq!(offered(secret), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn offered_only_where_allowed_and_results_are_quoted_blocks() {
        let st = state(true);
        let old = chat(&st, "Dentist", false, "Dentist in Lisbon on Friday");
        let asking = chat(&st, "Today", false, "hi");
        let secret = chat(&st, "Secret", true, "Dentist secret");
        let t = ChatSearch {
            state: Arc::clone(&st),
            conversation_id: asking,
        };
        assert_eq!(t.specs().len(), 1);
        let out = t.execute_with(&call("dentist"), standin).await;
        assert!(!out.is_error);
        let text = match &out.content[0] {
            dn_core::chat::ContentPart::Text { text } => text.clone(),
            other => panic!("{other:?}"),
        };
        assert!(text.starts_with(dn_core::untrusted::NOTICE), "{text}");
        assert!(text.contains(&old.to_string()) && text.contains("chat=\"Dentist\""));
        assert!(!text.contains("secret"), "never an incognito chat");
        // An incognito chat isn't offered the tool, and a call from it is refused.
        let inc = ChatSearch {
            state: Arc::clone(&st),
            conversation_id: secret,
        };
        assert!(inc.specs().is_empty());
        assert!(inc.execute_with(&call("dentist"), standin).await.is_error);
        // Memory off: not offered, and refused at the call too.
        dn_memory::set_settings(
            &st.db().unwrap(),
            &dn_memory::Scope::Account,
            dn_memory::Settings {
                enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(t.specs().is_empty());
        assert!(t.execute_with(&call("dentist"), standin).await.is_error);
        assert!(t.execute_with(&call("  "), standin).await.is_error);
    }

    /// ADR-0022: a hit from a chat that read a connected service carries that origin, so
    /// the run inherits it, and the gate withholds it from a cloud model without consent.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tagged_hit_tags_the_run_and_needs_consent_for_a_cloud_model() {
        use dn_core::origin::{Locality, OriginId, Origins};
        let st = state(true);
        let gmail = OriginId::new("mcp:gmail").unwrap();
        let tagged = {
            let db = st.db().unwrap();
            let c = store::create_conversation_with(&db, "Mail", None, false).unwrap();
            store::add_message(&db, c.id, NewMessage::user_text("what did Ann say")).unwrap();
            let stamp = dn_store::retention::stamp(&db, &gmail).unwrap();
            // The answer that quoted the mail carries its origin.
            let a = store::add_message(&db, c.id, NewMessage::assistant_placeholder(None)).unwrap();
            store::finish_message_with_origins(
                &db,
                a.id,
                store::MessageOutcome {
                    content: vec![dn_core::chat::ContentPart::Text {
                        text: "Ann wrote that the invoice is due Friday".into(),
                    }],
                    tool_calls: vec![],
                    status: store::MessageStatus::Complete,
                    finish_reason: None,
                    error: None,
                    web_citations: vec![],
                    search_suggestions: None,
                },
                &Origins::one(gmail.clone(), stamp),
            )
            .unwrap();
            chats::index_chat(&db, c.id, None, &|_| false).unwrap();
            c.id
        };
        let asking = chat(&st, "Today", false, "hi");
        let t = ChatSearch {
            state: Arc::clone(&st),
            conversation_id: asking,
        };
        let out = t.execute_with(&call("invoice"), standin).await;
        assert!(!out.is_error);
        assert!(
            out.origins.get(&gmail).is_some(),
            "the hit from {tagged} carries mcp:gmail"
        );

        let mut settings = st.settings().unwrap();
        settings
            .data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&settings).unwrap();
        let gate = |locality| crate::artifacts::OriginGate {
            state: Arc::clone(&st),
            locality,
            run: Arc::new(std::sync::Mutex::new(Origins::new())),
        };
        // A cloud model without consent: withheld, and the run reads nothing of it.
        let cloud = gate(Locality::Cloud);
        let refused = cloud.admit(out.clone());
        assert!(refused.is_error && refused.origins.is_empty());
        assert!(super::summary_text(&refused).contains("content from"));
        assert!(cloud.read().is_empty());
        // A local model: let through, and the run inherits the origin.
        let local = gate(Locality::LocalNetwork);
        assert!(!local.admit(out.clone()).is_error);
        assert!(local.read().get(&gmail).is_some());
        // With consent, a cloud model gets it too.
        settings.cloud_consent.insert("mcp:gmail".into());
        st.save_settings(&settings).unwrap();
        let cloud = gate(Locality::Cloud);
        assert!(!cloud.admit(out).is_error);
        assert!(cloud.read().get(&gmail).is_some());
    }

    /// ADR-0033 §3.5: text found in a chat that read a document brings that read along, so
    /// the searching chat's risky calls ask too. A chat that read nothing passes nothing on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_hit_from_a_chat_that_read_a_document_marks_the_searching_chat() {
        let dir = std::env::temp_dir().join(format!("dn-chat-search-{}", Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        let exec = st.executor.clone().expect("the app has an executor");
        let reads = |id: Id| exec.gate().reads(&format!("conv:{id}"));
        let plain = chat(&st, "Lunch", false, "Lunch on Friday at noon");
        let asking = chat(&st, "Today", false, "hi");
        let t = ChatSearch {
            state: Arc::clone(&st),
            conversation_id: asking,
        };
        assert!(!t.execute_with(&call("lunch"), standin).await.is_error);
        assert!(reads(asking).is_empty(), "{plain} read nothing outside");

        let contract = chat(
            &st,
            "Contract",
            false,
            "The contract says the rent is due Friday",
        );
        exec.note_document_read(&format!("conv:{contract}"), "contract.pdf");
        // A restart: only the ledger knows what that chat read.
        exec.gate().forget_all_reads();
        assert!(!t.execute_with(&call("rent"), standin).await.is_error);
        let r = reads(asking);
        assert_eq!(r.len(), 1, "{r:?}");
        assert_eq!(r[0].kind, dn_tools::ReadKind::Document);
        assert_eq!(r[0].name, "contract.pdf");
        let _ = std::fs::remove_dir_all(dir);
    }
}
