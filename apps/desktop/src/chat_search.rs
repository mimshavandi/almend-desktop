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
use dn_memory::chats;
use std::sync::Arc;

pub use chats::TOOL_NAME;
/// The capability an agent manifest names to allow the tool.
pub const CAPABILITY_ID: &str = "memory.search_chats";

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
            // finds what the person paraphrases). No model: keyword search, as for project
            // files.
            let qv = crate::knowledge::query_vector(&state, &query).map_err(|e| {
                tracing::warn!("search_chats: {e}");
                "Earlier chats couldn't be searched: the embedding model failed. Check it in \
                 Settings › Models."
                    .to_owned()
            })?;
            let db = state.db().map_err(|e| e.message)?;
            // Read again: what may be searched is decided by the chat as it is now.
            let asking = dn_store::chat::get_conversation(&db, conversation_id)
                .map_err(|e| e.to_string())?;
            let found =
                chats::search(&db, &asking, &query, qv.as_ref()).map_err(|e| e.to_string())?;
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
        chats::index_chat(&db, c.id, None).unwrap();
        c.id
    }

    fn call(query: &str) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: TOOL_NAME.into(),
            arguments: serde_json::json!({ "query": query }),
        }
    }

    #[test]
    fn the_shipped_assistant_doesnt_offer_it_yet() {
        let st = state(false);
        let conv = chat(&st, "a", false, "x");
        let t = ChatSearch {
            state: st,
            conversation_id: conv,
        };
        assert!(t.specs().is_empty(), "turned on with the Memory page");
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
        let out = t.execute(&call("dentist")).await;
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
        assert!(inc.execute(&call("dentist")).await.is_error);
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
        assert!(t.execute(&call("dentist")).await.is_error);
        assert!(t.execute(&call("  ")).await.is_error);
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
            chats::index_chat(&db, c.id, None).unwrap();
            c.id
        };
        let asking = chat(&st, "Today", false, "hi");
        let t = ChatSearch {
            state: Arc::clone(&st),
            conversation_id: asking,
        };
        let out = t.execute(&call("invoice")).await;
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
}
