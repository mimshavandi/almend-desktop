//! Searching a connected service again for content that expired (#484, ADR-0022 §3b).
//!
//! An expired message keeps only which service it came from and its own time
//! ([`dn_store::retention::SearchHint`]). When the person asks, a search of that service is
//! built from their own words around the message in that chat and a date range around its
//! time, and run like any tool call (approval, ledger, a fresh origin stamp). The matches
//! are held here, in memory only, until the person puts back the ones they choose: a new
//! message after the marker, with a new 30-day period. Nothing runs by itself.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_core::chat::{ContentPart, Role};
use dn_core::origin::Origins;
use dn_core::{CoreError, Id};
use dn_store::chat::{MessageStatus, NewMessage, StoredMessage};
use dn_store::retention::SearchHint;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Searches one "search again" over a chat or project runs at most. A first value, to be
/// tuned (#732).
pub const MAX_SEARCHES_PER_RUN: usize = 50;

/// The date range searched: this many days either side of the removed message.
const WINDOW_DAYS: i64 = 7;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Words taken from the person's messages for one search.
const MAX_WORDS: usize = 8;
/// How long matches wait for the person to choose, and how many searches wait at once.
const PENDING_FOR: Duration = Duration::from_secs(30 * 60);
const MAX_PENDING: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Mail,
    Calendar,
}

/// The services that can be searched again: the Connect entry's server id and its search
/// tool.
const SEARCHES: &[(&str, &str, Kind)] = &[
    ("gmail", "search_threads", Kind::Mail),
    ("google-calendar", "search_events", Kind::Calendar),
];

/// How a connected server stands, for the refusals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerState {
    Ready,
    NeedsSignIn,
    NotRunning,
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Runs one tool of a connected server for the person. The app's is the tool executor
/// (approval, ledger and origin tagging apply); tests use a fake.
pub trait Searcher: Send + Sync {
    fn state(&self, server: &str) -> ServerState;
    fn input_schema(&self, server: &str, tool: &str) -> Option<Value>;
    fn run<'a>(
        &'a self,
        conversation: Id,
        server: &'a str,
        tool: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<dn_tools::McpCallOutput, CoreError>>;
}

impl Searcher for dn_tools::Executor {
    fn state(&self, server: &str) -> ServerState {
        match self.client(server).map(|c| c.status()) {
            Some(dn_tools::ConnectionStatus::NeedsAuth) => ServerState::NeedsSignIn,
            Some(_) => ServerState::Ready,
            None => ServerState::NotRunning,
        }
    }

    fn input_schema(&self, server: &str, tool: &str) -> Option<Value> {
        self.capabilities()
            .into_iter()
            .find(|c| c.server_id == server && c.tool_name == tool)
            .map(|c| c.spec.input_schema)
    }

    fn run<'a>(
        &'a self,
        conversation: Id,
        server: &'a str,
        tool: &'a str,
        arguments: Value,
    ) -> BoxFuture<'a, Result<dn_tools::McpCallOutput, CoreError>> {
        Box::pin(async move {
            let cap = self
                .capabilities()
                .into_iter()
                .find(|c| c.server_id == server && c.tool_name == tool)
                .ok_or_else(|| CoreError::Capability {
                    capability_id: format!("mcp.{server}.{tool}"),
                    user_message: "That service doesn't offer its search tool.".into(),
                    developer_message: format!("{server}: no `{tool}` tool"),
                    retryable: false,
                    reconnect_required: false,
                })?;
            let call = dn_core::chat::ToolCall {
                id: format!("search-again-{}", Id::new()),
                name: cap.spec.id,
                arguments,
            };
            let ctx = dn_tools::CallContext::new(Some(conversation.to_string()), Id::new());
            Ok(self.execute(&ctx, &call).await?.output)
        })
    }
}

/// Matches waiting for the person to choose, in memory only.
#[derive(Default)]
pub struct Pending(Mutex<HashMap<Id, Found>>);

struct Found {
    marker: Id,
    origins: Origins,
    candidates: Vec<String>,
    at: Instant,
}

impl Pending {
    fn hold(&self, found: Found) -> Id {
        let id = Id::new();
        if let Ok(mut m) = self.0.lock() {
            m.retain(|_, f| f.at.elapsed() < PENDING_FOR);
            if m.len() >= MAX_PENDING
                && let Some(oldest) = m.iter().min_by_key(|(_, f)| f.at).map(|(k, _)| *k)
            {
                m.remove(&oldest);
            }
            m.insert(id, found);
        }
        id
    }

    fn take(&self, id: Id) -> Option<Found> {
        let found = self.0.lock().ok()?.remove(&id)?;
        (found.at.elapsed() < PENDING_FOR).then_some(found)
    }
}

/// The matches of one search, for the person to choose from.
#[derive(Clone, Debug, Serialize)]
pub struct Candidates {
    pub search_id: Id,
    pub marker_id: Id,
    pub candidates: Vec<String>,
}

/// The matches of a search over a chat or project, grouped by removed message.
#[derive(Clone, Debug, Serialize)]
pub struct Batch {
    pub groups: Vec<Candidates>,
    /// Removed messages not searched because the run reached [`MAX_SEARCHES_PER_RUN`].
    pub not_searched: usize,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Scope {
    Chat(Id),
    Project(Id),
}

fn refused(msg: impl Into<String>) -> IpcError {
    IpcError::invalid(msg)
}

/// What one search of a removed message would send, after every refusal check.
struct Plan {
    hint: SearchHint,
    server: &'static str,
    tool: &'static str,
    arguments: Value,
}

fn plan(state: &AppState, searcher: &dyn Searcher, hint: SearchHint) -> IpcResult<Plan> {
    let settings = state.settings()?;
    let name = crate::origins::service_name(&settings, &hint.origin);
    let server_id = hint
        .origin
        .as_str()
        .strip_prefix("mcp:")
        .unwrap_or_default();
    let Some(&(server, tool, kind)) = SEARCHES.iter().find(|(s, ..)| *s == server_id) else {
        return Err(refused(format!("Almend can't search {name} again.")));
    };
    if !settings.mcp_servers.iter().any(|s| s.id == server) {
        return Err(refused(format!(
            "{name} isn't connected any more, so it can't be searched."
        )));
    }
    match searcher.state(server) {
        ServerState::Ready => {}
        ServerState::NeedsSignIn => {
            return Err(refused(format!("Sign in to {name} again to search it.")));
        }
        ServerState::NotRunning => {
            return Err(refused(format!(
                "{name} isn't running. Reconnect it to search it."
            )));
        }
    }
    let words = {
        let db = state.db()?;
        let msgs = dn_store::chat::list_messages(&db, hint.conversation_id)?;
        keywords(&own_words_around(&msgs, hint.message_id))
    };
    if words.is_empty() {
        return Err(refused(
            "There's nothing you wrote near this in the chat to search with.",
        ));
    }
    let schema = searcher
        .input_schema(server, tool)
        .ok_or_else(|| refused(format!("{name} doesn't offer its search tool (`{tool}`).")))?;
    let arguments = arguments(kind, &schema, &words, hint.at_ms).map_err(|props| {
        refused(format!(
            "{name}'s search tool takes arguments Almend doesn't know ({props}), so it \
                 wasn't run."
        ))
    })?;
    Ok(Plan {
        hint,
        server,
        tool,
        arguments,
    })
}

/// Runs a planned search and holds its matches.
async fn run_plan(
    state: &AppState,
    searcher: &dyn Searcher,
    plan: &Plan,
) -> IpcResult<(Origins, Vec<String>)> {
    // Stamped when the search starts: if access ends while it runs, what it found is refused.
    let origins = {
        let db = state.db()?;
        let stamp = dn_store::retention::stamp(&db, &plan.hint.origin)?;
        Origins::one(plan.hint.origin.clone(), stamp)
    };
    let out = searcher
        .run(
            plan.hint.conversation_id,
            plan.server,
            plan.tool,
            plan.arguments.clone(),
        )
        .await
        .map_err(crate::agent::model_error)?;
    if out.is_error {
        return Err(IpcError::new(
            "tool_failed",
            format!("The search failed: {}", out.text()),
        ));
    }
    dn_store::retention::check_writable(&*state.db()?, &origins)?;
    let candidates = out
        .content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .filter(|t| !t.trim().is_empty())
        .map(str::to_owned)
        .collect();
    Ok((origins, candidates))
}

fn hint_of(state: &AppState, marker: Id) -> IpcResult<SearchHint> {
    dn_store::retention::search_hint(&*state.db()?, marker)?
        .ok_or_else(|| refused("This message has nothing to search for again."))
}

/// Searches the service a removed message came from again (#484). Only when the person
/// asks; the matches wait for them to choose.
pub async fn search_one(
    state: &AppState,
    searcher: &dyn Searcher,
    marker: Id,
) -> IpcResult<Candidates> {
    let plan = plan(state, searcher, hint_of(state, marker)?)?;
    let (origins, candidates) = run_plan(state, searcher, &plan).await?;
    let search_id = state.removed_searches.hold(Found {
        marker,
        origins,
        candidates: candidates.clone(),
        at: Instant::now(),
    });
    Ok(Candidates {
        search_id,
        marker_id: marker,
        candidates,
    })
}

/// The same for every removed message in a chat or project, up to
/// [`MAX_SEARCHES_PER_RUN`] searches. Messages that would send the same search share it.
pub async fn search_in(
    state: &AppState,
    searcher: &dyn Searcher,
    scope: Scope,
) -> IpcResult<Batch> {
    let hints = {
        let db = state.db()?;
        let chats = match scope {
            Scope::Chat(id) => vec![dn_store::chat::get_conversation(&db, id)?.id],
            Scope::Project(id) => dn_store::chat::list_project_conversations(&db, id)?
                .into_iter()
                .map(|c| c.id)
                .collect(),
        };
        dn_store::retention::search_hints(&db, &chats)?
    };
    let mut groups = Vec::new();
    let mut done: Vec<(Id, String, Origins, Vec<String>)> = Vec::new();
    let mut not_searched = 0;
    for hint in hints {
        let marker = hint.message_id;
        let plan = plan(state, searcher, hint)?;
        let key = plan.arguments.to_string();
        let shared = done
            .iter()
            .find(|(c, k, ..)| *c == plan.hint.conversation_id && *k == key)
            .map(|(.., o, found)| (o.clone(), found.clone()));
        let (origins, candidates) = match shared {
            Some(s) => s,
            None if done.len() >= MAX_SEARCHES_PER_RUN => {
                not_searched += 1;
                continue;
            }
            None => {
                let (o, found) = run_plan(state, searcher, &plan).await?;
                done.push((plan.hint.conversation_id, key, o.clone(), found.clone()));
                (o, found)
            }
        };
        let search_id = state.removed_searches.hold(Found {
            marker,
            origins,
            candidates: candidates.clone(),
            at: Instant::now(),
        });
        groups.push(Candidates {
            search_id,
            marker_id: marker,
            candidates,
        });
    }
    Ok(Batch {
        groups,
        not_searched,
    })
}

/// Puts back the matches the person chose, as a new message right after the marker, with
/// the origin stamped when the search ran (a new 30-day period). The marker stays.
pub fn put_back(state: &AppState, search_id: Id, chosen: &[usize]) -> IpcResult<StoredMessage> {
    let found = state
        .removed_searches
        .take(search_id)
        .ok_or_else(|| IpcError::new("not_found", "That search has ended. Search again."))?;
    if chosen.is_empty() || chosen.iter().any(|&i| i >= found.candidates.len()) {
        return Err(refused("Choose at least one of the matches."));
    }
    let text = chosen
        .iter()
        .map(|&i| found.candidates[i].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let m = NewMessage {
        role: Role::Assistant,
        content: vec![ContentPart::Text { text }],
        tool_call_id: None,
        model: None,
        status: MessageStatus::Complete,
        origins: Origins::new(),
    }
    .with_origins(found.origins);
    Ok(dn_store::chat::add_message_after(
        &*state.db()?,
        found.marker,
        m,
    )?)
}

/// The text of the person's own messages nearest the removed one: up to two before it
/// (nearest first) and one after.
fn own_words_around(msgs: &[StoredMessage], marker: Id) -> Vec<String> {
    let Some(at) = msgs.iter().position(|m| m.id == marker) else {
        return vec![];
    };
    let own = |m: &&StoredMessage| m.role == Role::User && !m.redacted;
    let before = msgs[..at].iter().rev().filter(own).take(2);
    let after = msgs[at + 1..].iter().filter(own).take(1);
    before.chain(after).map(|m| m.text()).collect()
}

/// Search words from the person's text: letters and digits only (so nothing they wrote
/// becomes a search operator), at least four characters, without common words, at most
/// [`MAX_WORDS`], in the order they appear.
fn keywords(texts: &[String]) -> Vec<String> {
    const COMMON: &[&str] = &[
        "that", "this", "with", "from", "have", "what", "when", "where", "which", "about", "there",
        "their", "would", "could", "should", "please", "thanks", "into", "your", "will", "just",
        "they", "them", "were", "been", "some", "more", "also", "than",
    ];
    let mut out: Vec<String> = Vec::new();
    for t in texts {
        for w in t.split(|c: char| !c.is_alphanumeric()) {
            let w = w.to_lowercase();
            if w.chars().count() >= 4 && !COMMON.contains(&w.as_str()) && !out.contains(&w) {
                out.push(w);
                if out.len() == MAX_WORDS {
                    return out;
                }
            }
        }
    }
    out
}

/// The search tool's arguments, by the names its own input schema gives. `Err` lists the
/// schema's properties when the ones needed aren't there.
fn arguments(kind: Kind, schema: &Value, words: &[String], at_ms: i64) -> Result<Value, String> {
    let props = schema["properties"].as_object();
    let has = |n: &str| props.is_some_and(|p| p.contains_key(n));
    let listed = || {
        props
            .map(|p| p.keys().cloned().collect::<Vec<_>>().join(", "))
            .unwrap_or_default()
    };
    let query = ["query", "q"]
        .into_iter()
        .find(|n| has(n))
        .ok_or_else(listed)?;
    let from = at_ms - WINDOW_DAYS * DAY_MS;
    // `before:` and an end time are exclusive: the whole last day counts.
    let to = at_ms + (WINDOW_DAYS + 1) * DAY_MS;
    match kind {
        Kind::Mail => {
            let q = format!(
                "({}) after:{} before:{}",
                words.join(" OR "),
                date(from, '/'),
                date(to, '/')
            );
            Ok(json!({ query: q }))
        }
        Kind::Calendar => {
            let (min, max) = [
                ("timeMin", "timeMax"),
                ("time_min", "time_max"),
                ("startTime", "endTime"),
                ("start_time", "end_time"),
            ]
            .into_iter()
            .find(|(a, b)| has(a) && has(b))
            .ok_or_else(listed)?;
            let at = |ms| format!("{}T00:00:00Z", date(ms, '-'));
            Ok(json!({ query: words.join(" "), min: at(from), max: at(to) }))
        }
    }
}

/// The UTC date of `ms` as `YYYY{sep}MM{sep}DD` (days to civil date, H. Hinnant).
fn date(ms: i64, sep: char) -> String {
    let z = ms.div_euclid(DAY_MS) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{sep}{m:02}{sep}{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::origin::{OriginId, Removal};
    use std::sync::Arc;

    const SENTINEL: &str = "Invoice 4471 from Northwind, msg-17ab9c";

    /// A Gmail server that answers every search with two matches and counts the calls.
    struct Fake {
        state: Mutex<ServerState>,
        calls: Mutex<Vec<Value>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                state: Mutex::new(ServerState::Ready),
                calls: Mutex::new(vec![]),
            }
        }
        fn calls(&self) -> Vec<Value> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Searcher for Fake {
        fn state(&self, _: &str) -> ServerState {
            *self.state.lock().unwrap()
        }
        fn input_schema(&self, _: &str, _: &str) -> Option<Value> {
            Some(json!({"type": "object", "properties": {"query": {"type": "string"}}}))
        }
        fn run<'a>(
            &'a self,
            _: Id,
            _: &'a str,
            _: &'a str,
            arguments: Value,
        ) -> BoxFuture<'a, Result<dn_tools::McpCallOutput, CoreError>> {
            self.calls.lock().unwrap().push(arguments);
            Box::pin(async {
                Ok(dn_tools::McpCallOutput {
                    content: json!([
                        {"type": "text", "text": "Northwind: invoice 4471 attached"},
                        {"type": "text", "text": "Northwind: reminder"}
                    ]),
                    structured_content: None,
                    is_error: false,
                    origins: Default::default(),
                })
            })
        }
    }

    fn gmail() -> OriginId {
        OriginId::mcp("gmail").unwrap()
    }

    fn app() -> Arc<AppState> {
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let st = Arc::new(AppState::new(
            conn,
            crate::models::ModelRegistry::default(),
            crate::secrets::Keys::memory(),
        ));
        let input = crate::mcp::ServerInput {
            id: "gmail".into(),
            name: None,
            transport: crate::mcp::TransportInput::StreamableHttp {
                url: "https://gmail.example.test/mcp".into(),
                headers: vec![],
                oauth: true,
                scopes: vec![],
                client_id: None,
                client_secret: None,
                auth_hosts: vec![],
            },
        };
        st.save_mcp_server(&input, None).unwrap();
        let mut s = st.settings().unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        st.save_settings(&s).unwrap();
        st
    }

    /// A chat in `project` where the person asked about `words`, then a Gmail result came.
    /// Returns the Gmail result's id.
    fn chat_with_mail(st: &AppState, project: Option<Id>, words: &str) -> Id {
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation_in(&db, "Mail", project)
            .unwrap()
            .id;
        dn_store::chat::add_message(&db, conv, NewMessage::user_text(words)).unwrap();
        let stamp = dn_store::retention::stamp(&db, &gmail()).unwrap();
        dn_store::chat::add_message(
            &db,
            conv,
            NewMessage::tool_result("call-1", SENTINEL).with_origins(Origins::one(gmail(), stamp)),
        )
        .unwrap()
        .id
    }

    fn expire(st: &AppState) {
        let removal = Removal::Expire {
            origin: gmail(),
            before_ms: dn_store::retention::clock_now(&st.db().unwrap()).unwrap() + 1,
        };
        dn_store::retention::run(&mut st.db().unwrap(), &removal, crate::origins::REMOVERS)
            .unwrap();
    }

    #[tokio::test]
    async fn a_removed_message_keeps_no_content_and_no_id() {
        let st = app();
        let marker = chat_with_mail(&st, None, "Where's the Northwind invoice?");
        expire(&st);
        let db = st.db().unwrap();
        for needle in [SENTINEL, "msg-17ab9c", "4471"] {
            assert!(
                crate::origins::tests::tables_holding(&db, needle).is_empty(),
                "{needle} is gone everywhere"
            );
        }
        let hint = dn_store::retention::search_hint(&db, marker)
            .unwrap()
            .unwrap();
        assert_eq!(hint.origin, gmail());
    }

    #[tokio::test]
    async fn a_search_runs_only_when_asked_with_the_persons_words_and_dates() {
        let st = app();
        let fake = Fake::new();
        let marker = chat_with_mail(&st, None, "Where's the Northwind invoice?");
        expire(&st);
        let settings = st.settings().unwrap();
        crate::origins::sweep(&mut st.db().unwrap(), &settings).unwrap();
        assert!(
            fake.calls().is_empty(),
            "expiry and the sweep search nothing"
        );

        let found = search_one(&st, &fake, marker).await.unwrap();
        assert_eq!(found.candidates.len(), 2);
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        let at = dn_store::retention::search_hint(&st.db().unwrap(), marker)
            .unwrap()
            .unwrap()
            .at_ms;
        // Common words go; operators can't come from what the person wrote.
        let q = format!(
            "(northwind OR invoice) after:{} before:{}",
            date(at - 7 * DAY_MS, '/'),
            date(at + 8 * DAY_MS, '/')
        );
        assert_eq!(calls[0], json!({ "query": q }));
        let conv = dn_store::retention::search_hint(&st.db().unwrap(), marker)
            .unwrap()
            .unwrap()
            .conversation_id;
        assert_eq!(
            dn_store::chat::list_messages(&st.db().unwrap(), conv)
                .unwrap()
                .len(),
            2,
            "nothing is written until the person chooses"
        );
    }

    #[test]
    fn dates_and_words_are_plain() {
        assert_eq!(date(0, '/'), "1970/01/01");
        assert_eq!(date(1_765_324_800_000, '-'), "2025-12-10");
        assert_eq!(
            keywords(&["from:boss@x.com OR label:secret \"quoted\" this".into()]),
            ["boss", "label", "secret", "quoted"]
        );
    }

    #[tokio::test]
    async fn a_search_over_a_project_stops_at_the_cap() {
        let st = app();
        let fake = Fake::new();
        let project = dn_store::project::create_project(&st.db().unwrap(), "Mail")
            .unwrap()
            .id;
        for i in 0..MAX_SEARCHES_PER_RUN + 10 {
            chat_with_mail(&st, Some(project), &format!("invoice case{i:04}"));
        }
        expire(&st);
        let batch = search_in(&st, &fake, Scope::Project(project))
            .await
            .unwrap();
        assert_eq!(fake.calls().len(), MAX_SEARCHES_PER_RUN);
        assert_eq!(batch.groups.len(), MAX_SEARCHES_PER_RUN);
        assert_eq!(batch.not_searched, 10);
    }

    #[tokio::test]
    async fn a_search_is_refused_without_sign_in_after_disconnect_or_revocation() {
        let st = app();
        let fake = Fake::new();
        let marker = chat_with_mail(&st, None, "Where's the Northwind invoice?");
        expire(&st);

        *fake.state.lock().unwrap() = ServerState::NeedsSignIn;
        let e = search_one(&st, &fake, marker).await.unwrap_err();
        assert!(e.message.contains("Sign in"), "{}", e.message);
        *fake.state.lock().unwrap() = ServerState::Ready;

        let mut s = st.settings().unwrap();
        let kept = s.mcp_servers.clone();
        s.mcp_servers.clear();
        st.save_settings(&s).unwrap();
        let e = search_one(&st, &fake, marker).await.unwrap_err();
        assert!(e.message.contains("isn't connected"), "{}", e.message);
        s.mcp_servers = kept;
        st.save_settings(&s).unwrap();

        dn_store::retention::revoke_and_remove(
            &mut st.db().unwrap(),
            &gmail(),
            crate::origins::REMOVERS,
        )
        .unwrap();
        let e = search_one(&st, &fake, marker).await.unwrap_err();
        assert!(e.message.contains("nothing to search"), "{}", e.message);
        assert!(fake.calls().is_empty(), "no refused search was sent");
    }

    #[tokio::test]
    async fn what_is_put_back_follows_the_marker_and_expires_30_days_later() {
        let st = app();
        let fake = Fake::new();
        let marker = chat_with_mail(&st, None, "Where's the Northwind invoice?");
        expire(&st);
        let found = search_one(&st, &fake, marker).await.unwrap();
        let put = put_back(&st, found.search_id, &[0]).unwrap();
        assert_eq!(put.text(), "Northwind: invoice 4471 attached");
        assert_eq!(put.role, Role::Assistant);
        let stamp = put.origins.get(&gmail()).unwrap();
        let msgs = dn_store::chat::list_messages(&st.db().unwrap(), put.conversation_id).unwrap();
        let at = msgs.iter().position(|m| m.id == marker).unwrap();
        assert_eq!(msgs[at + 1].id, put.id, "right after the marker");
        assert!(msgs[at].redacted, "the marker stays");
        assert!(
            put_back(&st, found.search_id, &[1]).is_err(),
            "a search is put back once"
        );

        // The clock can't be moved a month ahead, so the stamp is moved back instead.
        let minute = 60 * 1000;
        let settings = st.settings().unwrap();
        let removed_when_aged = |age: i64| {
            let mut db = st.db().unwrap();
            let now = dn_store::retention::clock_now(&db).unwrap();
            db.execute(
                "UPDATE store_messages SET origins = json_set(origins, '$.\"mcp:gmail\".first_at_ms', ?1)
                 WHERE id = ?2",
                rusqlite::params![now - age, put.id.to_string()],
            )
            .unwrap();
            crate::origins::sweep(&mut db, &settings).unwrap();
            dn_store::chat::list_messages(&db, put.conversation_id)
                .unwrap()
                .into_iter()
                .find(|m| m.id == put.id)
                .unwrap()
                .redacted
        };
        assert!(stamp.first_at_ms > 0);
        assert!(!removed_when_aged(30 * DAY_MS - minute), "kept for 30 days");
        assert!(removed_when_aged(30 * DAY_MS + minute), "then removed");
    }
}
