//! Memory suggestions from chats (ADR-0020 §4.1): after an answer is stored, the chat's own
//! model reads the turn in the background and suggests things worth remembering.
//!
//! What it suggests goes through `dn_memory::extract`, which only adds: a suggestion waits
//! for the person's Keep unless "Remember without asking" applies; someone else's content
//! is read only by a model on this computer and always waits; each quote is checked
//! against its source; and health, money, ID numbers and passwords are never kept. It does
//! not run for an incognito chat or with memory off. With a pay-per-use model it runs only
//! when the person allowed it (Settings › Memory): each pass is another request that costs.

use crate::state::AppState;
use dn_core::Id;
use dn_core::chat::{ChatModel, Role};
use dn_core::model::ModelRef;
use dn_memory::extract::{ChatRef, Excerpt, ModelUse, Who, extract};
use dn_store::chat as store;
use std::sync::Arc;

/// Why a pass didn't run (logged; never an error).
#[derive(Debug, PartialEq, Eq)]
enum Skip {
    /// A pay-per-use model and the person hasn't allowed it.
    PaidModel,
    Incognito,
    MemoryOff,
    NothingToRead,
    /// No connection for the pass (a test, or a database that couldn't be opened).
    NoConnection,
}

/// Whether a pass with `model` would cost per use: a model on this computer or network
/// never does, and neither does one on a free plan the person added from a preset. Any
/// other cloud model counts as paid, since nothing says otherwise.
fn pay_per_use(settings: &crate::settings::Settings, model: &ModelRef) -> bool {
    if crate::origins::locality(settings, model) != dn_core::origin::Locality::Cloud {
        return false;
    }
    let on_a_free_plan = match model {
        ModelRef::Remote { endpoint_id, .. } => settings
            .remote_servers
            .iter()
            .any(|s| &s.id == endpoint_id && s.preset.is_some()),
        _ => false,
    };
    !on_a_free_plan
}

/// Reads the turn that just finished, in the background. It never delays or fails the
/// answer: what goes wrong is logged.
pub(crate) fn after_answer(
    state: &Arc<AppState>,
    conversation_id: Id,
    model: ModelRef,
    backend: Arc<dyn ChatModel>,
) {
    let state = Arc::clone(state);
    tauri::async_runtime::spawn(async move {
        match run(&state, conversation_id, model, backend).await {
            Ok(Ok(report)) => {
                if !report.added.is_empty() {
                    tracing::info!("{} memory suggestion(s) from a chat", report.added.len());
                }
                for d in &report.dropped {
                    tracing::debug!("a memory candidate was dropped: {}", d.reason);
                }
            }
            Ok(Err(skip)) => tracing::debug!("no memory pass for the chat: {skip:?}"),
            Err(e) => tracing::warn!("the memory pass for a chat failed: {e}"),
        }
    });
}

async fn run(
    state: &Arc<AppState>,
    conversation_id: Id,
    model: ModelRef,
    backend: Arc<dyn ChatModel>,
) -> Result<Result<dn_memory::extract::Report, Skip>, String> {
    // Listed first, so Stop everything reaches the pass wherever it is.
    let cancel = dn_agent::CancelToken::new();
    let _listed = state.track_side_call(&cancel);
    let blocked = {
        let settings = state.settings().map_err(|e| e.message)?;
        pay_per_use(&settings, &model) && !settings.memory_from_paid_models
    };
    if blocked {
        return Ok(Err(Skip::PaidModel));
    }
    let Some(db) = state.memory_db.clone() else {
        return Ok(Err(Skip::NoConnection));
    };
    // What this turn said, read where the chat is stored.
    let read = {
        let st = Arc::clone(state);
        tauri::async_runtime::spawn_blocking(move || {
            let main = st.db().map_err(|e| e.message)?;
            let chat =
                store::get_conversation(&main, conversation_id).map_err(|e| e.to_string())?;
            if chat.incognito {
                return Ok(Err(Skip::Incognito));
            }
            if !dn_memory::enabled(&main).map_err(|e| e.to_string())? {
                return Ok(Err(Skip::MemoryOff));
            }
            let messages =
                store::list_messages(&main, conversation_id).map_err(|e| e.to_string())?;
            let blocks = dn_store::block_send::for_conversation(&main, conversation_id)
                .map_err(|e| e.to_string())?;
            let excerpts = last_turn(&messages, &blocks);
            if excerpts.is_empty() {
                return Ok(Err(Skip::NothingToRead));
            }
            Ok::<_, String>(Ok((chat, excerpts)))
        })
        .await
        .map_err(|e| e.to_string())??
    };
    let (chat, excerpts) = match read {
        Ok(r) => r,
        Err(skip) => return Ok(Err(skip)),
    };
    // The pass waits on a model for a while: it has a connection of its own, and runs where
    // a wait doesn't hold up the async workers.
    let report = tauri::async_runtime::spawn_blocking(move || {
        let conn = db
            .lock()
            .map_err(|_| "the memory connection is unavailable".to_string())?;
        let own = ModelUse {
            model: &*backend,
            model_ref: model.clone(),
            cancel: cancel.clone(),
        };
        let title = chat.title.clone();
        let project = chat.project_id.map(|p| p.to_string());
        let chat_ref = ChatRef {
            conversation_id: &conversation_id.to_string(),
            title: &title,
            project_id: project.as_deref(),
            incognito: chat.incognito,
        };
        // Someone else's content goes only to a model on this computer: the chat's own, if
        // it is one. With any other, that part isn't read (the report says so).
        let local = own.is_local().then_some(&own);
        tauri::async_runtime::block_on(extract(&conn, &chat_ref, &excerpts, &own, local))
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(Ok(report))
}

/// The excerpts of the last turn: the person's message and what followed it. A tool's result
/// is someone else's content, named by where it came from; one that came from nowhere
/// connected isn't read. A message sent from an inline block is marked as that. What `recall`
/// returned is already memory, so it isn't suggested again (#1837).
fn last_turn(
    messages: &[store::StoredMessage],
    blocks: &std::collections::HashMap<Id, dn_store::block_send::BlockSend>,
) -> Vec<Excerpt> {
    let Some(start) = messages.iter().rposition(|m| m.role == Role::User) else {
        return Vec::new();
    };
    let recalls: std::collections::HashSet<&str> = messages[start..]
        .iter()
        .flat_map(|m| &m.tool_calls)
        .filter(|c| c.name == crate::recall::TOOL_NAME)
        .map(|c| c.id.as_str())
        .collect();
    messages[start..]
        .iter()
        .filter(|m| !m.redacted)
        .filter(|m| {
            m.tool_call_id
                .as_deref()
                .is_none_or(|id| !recalls.contains(id))
        })
        .filter_map(|m| {
            let text = m.text();
            if text.trim().is_empty() {
                return None;
            }
            let who = match m.role {
                Role::User => Who::User,
                Role::Assistant => Who::Assistant,
                Role::Tool => Who::ThirdParty {
                    from: m.origins.iter().next()?.0.to_string(),
                },
                _ => return None,
            };
            Some(Excerpt {
                message_id: m.id.to_string(),
                who,
                text,
                at: m.created_at,
                origins: m.origins.clone(),
                from_block: blocks.contains_key(&m.id),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::chat::{ChatRequest, ContentPart, EventStream, FinishReason, StreamEvent, Usage};
    use dn_memory::Status;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Answers every request with one memory candidate, and counts the requests.
    struct Reads(Mutex<usize>);
    struct Items(VecDeque<Result<StreamEvent, dn_core::CoreError>>);
    impl futures_core::Stream for Items {
        type Item = Result<StreamEvent, dn_core::CoreError>;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(self.0.pop_front())
        }
    }
    impl ChatModel for Reads {
        fn chat(&self, _: ChatRequest) -> EventStream {
            *self.0.lock().unwrap() += 1;
            let text = r#"{"candidates":[{"kind":"preference","subject":"you","text":"Flies from Hamburg","source_ids":["E1"],"quote":"I always fly from Hamburg","third_party":false,"from":null}]}"#;
            Box::pin(Items(
                vec![
                    Ok(StreamEvent::TextDelta { text: text.into() }),
                    Ok(StreamEvent::Done {
                        finish_reason: FinishReason::Stop,
                        usage: Usage::default(),
                    }),
                ]
                .into(),
            ))
        }
    }

    fn local() -> ModelRef {
        ModelRef::Local {
            model_id: "tiny".into(),
        }
    }

    fn cloud() -> ModelRef {
        ModelRef::Byok {
            provider_id: "anthropic".into(),
            model_id: "claude-x".into(),
        }
    }

    /// A chat with one finished turn.
    fn chat_with_a_turn(incognito: bool) -> (Arc<AppState>, Id, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("almend-memory-suggest-{}", Id::new()));
        let st = AppState::open_for_tests(&dir.join("db.sqlite3")).unwrap();
        let conv = {
            let db = st.db().unwrap();
            let c = store::create_conversation_with(&db, "Trip", None, incognito).unwrap();
            store::add_message(
                &db,
                c.id,
                store::NewMessage::user_text("I always fly from Hamburg."),
            )
            .unwrap();
            let mut a = store::NewMessage::assistant_placeholder(None);
            a.status = store::MessageStatus::Complete;
            a.content = vec![ContentPart::Text {
                text: "Noted.".into(),
            }];
            store::add_message(&db, c.id, a).unwrap();
            c.id
        };
        (st, conv, dir)
    }

    fn pending(st: &AppState) -> usize {
        let db = st.db().unwrap();
        dn_memory::list(
            &db,
            &dn_memory::Filter {
                status: Some(Status::Pending),
                ..Default::default()
            },
        )
        .unwrap()
        .len()
    }

    async fn pass(
        st: &Arc<AppState>,
        conv: Id,
        model: ModelRef,
    ) -> (Result<dn_memory::extract::Report, Skip>, usize) {
        let m = Arc::new(Reads(Mutex::new(0)));
        let r = run(st, conv, model, m.clone() as Arc<dyn ChatModel>)
            .await
            .unwrap();
        let n = *m.0.lock().unwrap();
        (r, n)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_local_model_suggests_and_the_suggestion_waits_for_keep() {
        let (st, conv, dir) = chat_with_a_turn(false);
        let (r, asked) = pass(&st, conv, local()).await;
        assert_eq!(asked, 1);
        assert_eq!(r.unwrap().added.len(), 1);
        assert_eq!(pending(&st), 1, "not kept until the person says so");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cloud_model_is_not_asked_until_the_person_allows_it() {
        let (st, conv, dir) = chat_with_a_turn(false);
        let (r, asked) = pass(&st, conv, cloud()).await;
        assert_eq!((r.err(), asked), (Some(Skip::PaidModel), 0));
        assert_eq!(pending(&st), 0);
        let mut s = st.settings().unwrap();
        s.memory_from_paid_models = true;
        st.save_settings(&s).unwrap();
        let (r, asked) = pass(&st, conv, cloud()).await;
        assert_eq!(asked, 1);
        assert_eq!(r.unwrap().added.len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_incognito_chat_or_memory_turned_off_asks_nothing() {
        let (st, conv, dir) = chat_with_a_turn(true);
        let (r, asked) = pass(&st, conv, local()).await;
        assert_eq!((r.err(), asked), (Some(Skip::Incognito), 0));
        let _ = std::fs::remove_dir_all(dir);

        let (st, conv, dir) = chat_with_a_turn(false);
        crate::memory::set_settings(&st, false, false, false).unwrap();
        let (r, asked) = pass(&st, conv, local()).await;
        assert_eq!((r.err(), asked), (Some(Skip::MemoryOff), 0));
        assert_eq!(pending(&st), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_cloud_model_not_on_a_free_plan_counts_as_paid() {
        let mut s = crate::settings::Settings::default();
        let server = |id: &str, url: &str, preset: Option<&str>| crate::settings::RemoteServer {
            id: id.into(),
            base_url: url.into(),
            preset: preset.map(str::to_owned),
            name: id.into(),
            family: dn_providers::ServerFamily::Unknown,
            models: vec![],
            forwards: None,
        };
        s.remote_servers = vec![
            server("free", "https://api.example.com/v1", Some("some-free-plan")),
            server("paid", "https://api.example.org/v1", None),
        ];
        let remote = |id: &str| ModelRef::Remote {
            endpoint_id: id.into(),
            model_id: "m".into(),
        };
        assert!(!pay_per_use(&s, &local()));
        assert!(pay_per_use(&s, &cloud()));
        assert!(
            !pay_per_use(&s, &remote("free")),
            "a free plan isn't per use"
        );
        assert!(pay_per_use(&s, &remote("paid")));
        assert!(pay_per_use(&s, &remote("unknown")), "unsure counts as paid");
    }

    #[test]
    fn the_last_turn_is_read_with_a_tools_result_named_by_its_source_and_one_from_nowhere_left_out()
    {
        let conv = Id::new();
        let msg = |role, text: &str, origins| store::StoredMessage {
            id: Id::new(),
            conversation_id: conv,
            role,
            content: vec![ContentPart::Text { text: text.into() }],
            tool_calls: vec![],
            tool_call_id: None,
            model: None,
            status: store::MessageStatus::Complete,
            finish_reason: None,
            error: None,
            created_at: 1,
            updated_at: 1,
            origins,
            redacted: false,
            web_citations: vec![],
            search_suggestions: None,
            versions: None,
        };
        let mail = dn_core::origin::Origins::one(
            dn_core::origin::OriginId::mcp("mail").unwrap(),
            dn_core::origin::Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        let all = vec![
            msg(Role::User, "an earlier question", Default::default()),
            msg(Role::Assistant, "an earlier answer", Default::default()),
            msg(Role::User, "I always fly from Hamburg.", Default::default()),
            msg(Role::Tool, "Alice: the review moved", mail),
            msg(Role::Tool, "an own tool's result", Default::default()),
            msg(Role::Assistant, "Noted.", Default::default()),
        ];
        let ex = last_turn(&all, &Default::default());
        let who: Vec<_> = ex.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(
            who,
            [
                "I always fly from Hamburg.",
                "Alice: the review moved",
                "Noted."
            ]
        );
        assert!(matches!(ex[1].who, Who::ThirdParty { .. }));
        assert_eq!(ex[0].who, Who::User);
    }

    /// #1837: what `recall` returned is memory already, origins and all, so it isn't offered
    /// again as a new memory; another tool's result in the same step still is.
    #[test]
    fn recalled_memories_arent_suggested_again() {
        let conv = Id::new();
        let mail = dn_core::origin::Origins::one(
            dn_core::origin::OriginId::mcp("mail").unwrap(),
            dn_core::origin::Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        let msg =
            |role, text: &str, calls: Vec<&str>, answers: Option<&str>| store::StoredMessage {
                id: Id::new(),
                conversation_id: conv,
                role,
                content: vec![ContentPart::Text { text: text.into() }],
                tool_calls: calls
                    .into_iter()
                    .map(|c| dn_core::chat::ToolCall {
                        id: c.into(),
                        name: if c == "r1" {
                            crate::recall::TOOL_NAME.into()
                        } else {
                            "mail.search".into()
                        },
                        arguments: serde_json::json!({}),
                    })
                    .collect(),
                tool_call_id: answers.map(str::to_owned),
                model: None,
                status: store::MessageStatus::Complete,
                finish_reason: None,
                error: None,
                created_at: 1,
                updated_at: 1,
                origins: if role == Role::Tool {
                    mail.clone()
                } else {
                    Default::default()
                },
                redacted: false,
                web_citations: vec![],
                search_suggestions: None,
                versions: None,
            };
        let all = vec![
            msg(Role::User, "Where do I fly?", vec![], None),
            msg(Role::Assistant, "Let me look.", vec!["r1", "m1"], None),
            msg(
                Role::Tool,
                "SOURCE M1: Flies to Lisbon in May",
                vec![],
                Some("r1"),
            ),
            msg(Role::Tool, "Bob: the hotel is booked", vec![], Some("m1")),
            msg(Role::Assistant, "To Lisbon.", vec![], None),
        ];
        let texts: Vec<_> = last_turn(&all, &Default::default())
            .into_iter()
            .map(|e| e.text)
            .collect();
        assert_eq!(
            texts,
            [
                "Where do I fly?",
                "Let me look.",
                "Bob: the hotel is booked",
                "To Lisbon."
            ]
        );
    }
}
