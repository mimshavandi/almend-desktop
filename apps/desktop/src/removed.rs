//! Searching a connected service again for content that expired (#484, ADR-0022 §3b).
//!
//! An expired message keeps only which service it came from and its own time
//! ([`dn_store::retention::SearchHint`]). When the person asks, a search of that service is
//! built from their own words around the message in that chat and a date range around its
//! time, and run like any tool call (approval, ledger, a fresh origin stamp). The matches
//! are held here, in memory only, until the person puts back the ones they choose: a tool
//! call and its result after the marker, quoted to the model as someone else's text like
//! any tool result, with a new 30-day period. Nothing runs by itself.

use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_core::chat::{Role, ToolCall};
use dn_core::origin::Origins;
use dn_core::{CoreError, Id};
use dn_store::chat::{MessageOutcome, MessageStatus, NewMessage, StoredMessage};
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

/// A server's tool as the model knows it.
pub struct ToolInfo {
    /// The name the model calls it by.
    pub llm_name: String,
    pub input_schema: Value,
}

/// Runs one tool of a connected server for the person. The app's is the tool executor
/// (approval, ledger and origin tagging apply); tests use a fake.
pub trait Searcher: Send + Sync {
    fn state(&self, server: &str) -> ServerState;
    fn tool(&self, server: &str, tool: &str) -> Option<ToolInfo>;
    fn run<'a>(
        &'a self,
        conversation: Id,
        incognito: bool,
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

    fn tool(&self, server: &str, tool: &str) -> Option<ToolInfo> {
        self.capabilities()
            .into_iter()
            .find(|c| c.server_id == server && c.tool_name == tool)
            .map(|c| ToolInfo {
                llm_name: c.llm_name,
                input_schema: c.spec.input_schema,
            })
    }

    fn run<'a>(
        &'a self,
        conversation: Id,
        incognito: bool,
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
            let call = ToolCall {
                id: format!("search-again-{}", Id::new()),
                name: cap.spec.id,
                arguments,
            };
            let mut ctx = dn_tools::CallContext::new(Some(conversation.to_string()), Id::new());
            ctx.incognito = incognito;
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
    llm_name: String,
    arguments: Value,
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

    /// Takes the search out if it's still waiting and `ok` accepts it; otherwise leaves it.
    fn take_if(&self, id: Id, ok: impl FnOnce(&Found) -> IpcResult<()>) -> IpcResult<Found> {
        let ended = || IpcError::new("not_found", "That search has ended. Search again.");
        let mut m = self.0.lock().map_err(|_| ended())?;
        let found = m
            .get(&id)
            .filter(|f| f.at.elapsed() < PENDING_FOR)
            .ok_or_else(ended)?;
        ok(found)?;
        m.remove(&id).ok_or_else(ended)
    }
}

/// The matches of one search, for the person to choose from.
#[derive(Clone, Debug, Serialize)]
pub struct Candidates {
    pub search_id: Id,
    pub marker_id: Id,
    /// One item per thread or event where the result could be split, as the service
    /// returned it.
    pub candidates: Vec<String>,
}

/// A removed message a run over a chat or project didn't search, and why.
#[derive(Clone, Debug, Serialize)]
pub struct Skipped {
    pub marker_id: Id,
    pub reason: String,
}

/// The matches of a search over a chat or project, grouped by removed message.
#[derive(Clone, Debug, Serialize)]
pub struct Batch {
    pub groups: Vec<Candidates>,
    /// Removed messages that can't be searched, each with its reason.
    pub skipped: Vec<Skipped>,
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

/// What one search of a removed message would send.
struct Plan {
    hint: SearchHint,
    server: &'static str,
    tool: &'static str,
    llm_name: String,
    arguments: Value,
}

/// Plans the search for one removed message. `Err` is a refusal for the whole service
/// (disconnected, sign-in needed); `Ok(Err(reason))` means this message alone can't be
/// searched.
fn plan(
    state: &AppState,
    searcher: &dyn Searcher,
    hint: SearchHint,
) -> IpcResult<Result<Plan, String>> {
    let settings = state.settings()?;
    let name = crate::origins::service_name(&settings, &hint.origin);
    let server_id = hint
        .origin
        .as_str()
        .strip_prefix("mcp:")
        .unwrap_or_default();
    let Some(&(server, tool, kind)) = SEARCHES.iter().find(|(s, ..)| *s == server_id) else {
        return Ok(Err(format!("Almend can't search {name} again.")));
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
        return Ok(Err(
            "There's nothing you wrote near this in the chat to search with.".into(),
        ));
    }
    let Some(info) = searcher.tool(server, tool) else {
        return Ok(Err(format!(
            "{name} doesn't offer its search tool (`{tool}`)."
        )));
    };
    let arguments = match arguments(kind, &info.input_schema, &words, hint.at_ms) {
        Ok(a) => a,
        Err(props) => {
            return Ok(Err(format!(
                "{name}'s search tool takes arguments Almend doesn't know ({props}), so it \
                 wasn't run."
            )));
        }
    };
    Ok(Ok(Plan {
        hint,
        server,
        tool,
        llm_name: info.llm_name,
        arguments,
    }))
}

/// Runs a planned search: the origins it was stamped with, and its matches.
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
    // A chat that can't be read counts as incognito: nothing kept is the safe side.
    let incognito = {
        let db = state.db()?;
        dn_store::chat::get_conversation(&db, plan.hint.conversation_id)
            .map_or(true, |c| c.incognito)
    };
    let out = searcher
        .run(
            plan.hint.conversation_id,
            incognito,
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
    Ok((origins, items(&out)))
}

/// The result's items, one per thread or event: the first list of objects in the
/// structured content, or in a text block that is JSON. A text block that isn't JSON is
/// one item.
fn items(out: &dn_tools::McpCallOutput) -> Vec<String> {
    fn list(v: &Value) -> Option<&Vec<Value>> {
        match v {
            Value::Array(a) if a.iter().all(Value::is_object) && !a.is_empty() => Some(a),
            Value::Object(o) => o.values().find_map(list),
            _ => None,
        }
    }
    let one = |v: &Value| serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string());
    if let Some(a) = out.structured_content.as_ref().and_then(list) {
        return a.iter().map(one).collect();
    }
    let mut found = Vec::new();
    for t in out
        .content
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .filter(|t| !t.trim().is_empty())
    {
        match serde_json::from_str::<Value>(t)
            .ok()
            .as_ref()
            .and_then(list)
        {
            Some(a) => found.extend(a.iter().map(one)),
            None => found.push(t.to_owned()),
        }
    }
    found
}

fn hint_of(state: &AppState, marker: Id) -> IpcResult<SearchHint> {
    dn_store::retention::search_hint(&*state.db()?, marker)?
        .ok_or_else(|| refused("This message has nothing to search for again."))
}

fn hold(state: &AppState, plan: &Plan, origins: Origins, candidates: Vec<String>) -> Candidates {
    let search_id = state.removed_searches.hold(Found {
        marker: plan.hint.message_id,
        origins,
        llm_name: plan.llm_name.clone(),
        arguments: plan.arguments.clone(),
        candidates: candidates.clone(),
        at: Instant::now(),
    });
    Candidates {
        search_id,
        marker_id: plan.hint.message_id,
        candidates,
    }
}

/// Searches the service a removed message came from again (#484). Only when the person
/// asks; the matches wait for them to choose.
pub async fn search_one(
    state: &AppState,
    searcher: &dyn Searcher,
    marker: Id,
) -> IpcResult<Candidates> {
    let plan = plan(state, searcher, hint_of(state, marker)?)?.map_err(refused)?;
    let (origins, candidates) = run_plan(state, searcher, &plan).await?;
    Ok(hold(state, &plan, origins, candidates))
}

/// The same for every removed message in a chat or project, up to
/// [`MAX_SEARCHES_PER_RUN`] searches. Every message is planned before any search runs;
/// those that can't be searched are skipped with a reason. Messages that would send the
/// same search share it. Matches are held only once every search has succeeded.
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
    let mut plans = Vec::new();
    let mut skipped = Vec::new();
    for hint in hints {
        let marker_id = hint.message_id;
        match plan(state, searcher, hint)? {
            Ok(p) => plans.push(p),
            Err(reason) => skipped.push(Skipped { marker_id, reason }),
        }
    }
    let mut results: Vec<(usize, Origins, Vec<String>)> = Vec::new();
    let mut runs: Vec<(Id, String, usize)> = Vec::new();
    let mut not_searched = 0;
    for (i, p) in plans.iter().enumerate() {
        let key = p.arguments.to_string();
        if let Some(&(.., first)) = runs
            .iter()
            .find(|(c, k, _)| *c == p.hint.conversation_id && *k == key)
        {
            let (_, o, found) = &results[first];
            results.push((i, o.clone(), found.clone()));
            continue;
        }
        if runs.len() >= MAX_SEARCHES_PER_RUN {
            not_searched += 1;
            continue;
        }
        let (o, found) = run_plan(state, searcher, p).await?;
        runs.push((p.hint.conversation_id, key, results.len()));
        results.push((i, o, found));
    }
    let groups = results
        .into_iter()
        .map(|(i, o, found)| hold(state, &plans[i], o, found))
        .collect();
    Ok(Batch {
        groups,
        skipped,
        not_searched,
    })
}

/// Puts back the matches the person chose, right after the marker: the search as a tool
/// call and the matches as its result, so the model reads them as someone else's text
/// like any tool result. Both carry the origin stamped when the search ran (a new 30-day
/// period). The marker stays. Returns the result message.
pub fn put_back(state: &AppState, search_id: Id, chosen: &[usize]) -> IpcResult<StoredMessage> {
    let found = state.removed_searches.take_if(search_id, |f| {
        if chosen.is_empty() || chosen.iter().any(|&i| i >= f.candidates.len()) {
            return Err(refused("Choose at least one of the matches."));
        }
        Ok(())
    })?;
    let text = chosen
        .iter()
        .map(|&i| found.candidates[i].as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    let db = state.db()?;
    let call = dn_store::chat::add_message_after(
        &db,
        found.marker,
        NewMessage::assistant_placeholder(None),
    )?;
    let call_id = format!("search-again-{}", Id::new());
    dn_store::chat::finish_message_with_origins(
        &db,
        call.id,
        MessageOutcome {
            content: vec![],
            tool_calls: vec![ToolCall {
                id: call_id.clone(),
                name: found.llm_name,
                arguments: found.arguments,
            }],
            status: MessageStatus::Complete,
            finish_reason: None,
            error: None,
            web_citations: vec![],
            search_suggestions: None,
        },
        &found.origins,
    )?;
    Ok(dn_store::chat::add_message_after(
        &db,
        call.id,
        NewMessage::tool_result(call_id, text).with_origins(found.origins),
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

    const SENTINEL: &str = "Invoice Q7ZK-4471 from Northwind, msg-17ab9c";

    /// A Gmail server that answers every search with two matches and counts the calls.
    struct Fake {
        state: Mutex<ServerState>,
        calls: Mutex<Vec<Value>>,
        /// The call (counted from 1) that fails, if any.
        fail_at: Mutex<Option<usize>>,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                state: Mutex::new(ServerState::Ready),
                calls: Mutex::new(vec![]),
                fail_at: Mutex::new(None),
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
        fn tool(&self, _: &str, _: &str) -> Option<ToolInfo> {
            Some(ToolInfo {
                llm_name: "gmail__search_threads".into(),
                input_schema: json!({"type": "object", "properties": {"query": {"type": "string"}}}),
            })
        }
        fn run<'a>(
            &'a self,
            _: Id,
            _: bool,
            _: &'a str,
            _: &'a str,
            arguments: Value,
        ) -> BoxFuture<'a, Result<dn_tools::McpCallOutput, CoreError>> {
            let mut calls = self.calls.lock().unwrap();
            calls.push(arguments);
            let fail = *self.fail_at.lock().unwrap() == Some(calls.len());
            Box::pin(async move {
                if fail {
                    return Err(CoreError::Cancelled);
                }
                // As a search tool answers: one text block holding every thread.
                let threads = json!({"threads": [
                    {"id": "t1", "subject": "Northwind: invoice Q7ZK-4471 attached"},
                    {"id": "t2", "subject": "Northwind: reminder"}
                ], "nextPageToken": null});
                Ok(dn_tools::McpCallOutput {
                    content: json!([{"type": "text", "text": threads.to_string()}]),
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
        for needle in [SENTINEL, "msg-17ab9c", "Q7ZK-4471"] {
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
    async fn a_project_run_skips_what_it_cant_search_and_holds_nothing_if_a_search_fails() {
        let st = app();
        let fake = Fake::new();
        let project = dn_store::project::create_project(&st.db().unwrap(), "Mail")
            .unwrap()
            .id;
        let wordless = chat_with_mail(&st, Some(project), "ok?");
        chat_with_mail(&st, Some(project), "invoice alpha");
        chat_with_mail(&st, Some(project), "invoice bravo");
        expire(&st);

        *fake.fail_at.lock().unwrap() = Some(2);
        assert!(
            search_in(&st, &fake, Scope::Project(project))
                .await
                .is_err()
        );
        assert!(
            st.removed_searches.0.lock().unwrap().is_empty(),
            "a failed run holds nothing"
        );

        *fake.fail_at.lock().unwrap() = None;
        let batch = search_in(&st, &fake, Scope::Project(project))
            .await
            .unwrap();
        assert_eq!(batch.groups.len(), 2);
        assert_eq!(batch.skipped.len(), 1);
        assert_eq!(batch.skipped[0].marker_id, wordless);
        assert!(batch.skipped[0].reason.contains("nothing you wrote"));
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
        assert!(
            put_back(&st, found.search_id, &[7]).is_err(),
            "a wrong choice is refused"
        );
        let put = put_back(&st, found.search_id, &[0]).unwrap();
        assert!(put.text().contains("invoice Q7ZK-4471 attached"));
        assert!(!put.text().contains("reminder"), "only the chosen thread");
        assert_eq!(put.role, Role::Tool, "read as someone else's text");
        let stamp = put.origins.get(&gmail()).unwrap();
        let msgs = dn_store::chat::list_messages(&st.db().unwrap(), put.conversation_id).unwrap();
        let at = msgs.iter().position(|m| m.id == marker).unwrap();
        let call = &msgs[at + 1];
        assert_eq!(call.role, Role::Assistant);
        assert_eq!(call.tool_calls[0].name, "gmail__search_threads");
        assert_eq!(call.tool_calls[0].id, put.tool_call_id.clone().unwrap());
        assert_eq!(
            call.origins, put.origins,
            "the call expires with its result"
        );
        assert_eq!(
            msgs[at + 2].id,
            put.id,
            "right after the marker and its call"
        );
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
