//! Settings › Memory (MemorySettings in the Design System, ADR-0020 §4.1): the switches, the
//! suggestions waiting for the person, the list, Why, Export and Delete all.
//!
//! The rows are dn-memory's. This page only reads and changes the **account's and the
//! projects'** memories: an add-on's own memory is shown on the add-on's page, so no call
//! here lists, exports or deletes a scope the caller didn't name, and every scope that comes
//! in from the page is checked ([`checked_scope`]). Everything returned is plain text for
//! the page to show as text.

use crate::commands::{AppStateRef, blocking};
use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_core::Id;
use dn_memory::{self as mem, Kind, Scope, Source, SourceKind, Status, Trust};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a deletion or dismissal can be undone (the Undo toast's 10 s, with margin).
const UNDO_WINDOW: Duration = Duration::from_secs(30);
/// The longest search text taken from the page.
const MAX_QUERY: usize = 200;

impl From<mem::MemoryError> for IpcError {
    fn from(e: mem::MemoryError) -> Self {
        use mem::MemoryError as E;
        match e {
            E::Off => IpcError::new("memory_off", "Memory is off. Turn it on to add memories."),
            E::NotFound(_) => IpcError::new("not_found", "That memory doesn't exist any more."),
            E::SourcesGone | E::OriginRemoved => IpcError::new("expired", e.to_string()),
            // The project it belonged to was deleted since: the same words as an Undo that ran out.
            E::ScopeGone(_) => IpcError::new("expired", "That can no longer be undone."),
            E::AliasTaken { .. } => IpcError::new("alias_taken", e.to_string()),
            E::Invalid(m) => IpcError::invalid(m),
            E::Sqlite(e) => {
                tracing::warn!("memory: {e}");
                IpcError::new("storage", "Couldn't read or save your memories.")
            }
        }
    }
}

// ---- what the page gets

/// A place memories apply: Everywhere (the account), or one project.
#[derive(Clone, Debug, Serialize)]
pub struct ScopeView {
    /// `account` or `project:<id>`.
    pub scope: String,
    /// "Everywhere", or the project's name.
    pub label: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryOverview {
    pub enabled: bool,
    pub remember_automatically: bool,
    /// Chats with a pay-per-use model may read answers for things to remember.
    pub from_paid_models: bool,
    /// Everywhere first, then each project by name.
    pub scopes: Vec<ScopeView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceView {
    pub kind: SourceKind,
    pub title: String,
    pub at: i64,
    /// The chat it came from, for a link to it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    /// The message it came from, for Open in chat (`message` sources only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// The words it came from, as written, and where they are in the message (ADR-0046).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<QuoteView>,
    /// The message isn't stored any more (Regenerate or an edit removed it): Source gone.
    pub gone: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct QuoteView {
    pub text: String,
    /// Character offsets (Unicode scalar values) into the message's text, end exclusive.
    pub start: u32,
    pub end: u32,
}

/// A map row's source (People, Organisations, Projects): listed by title and date only, not
/// checked against the chat.
impl From<&Source> for SourceView {
    fn from(s: &Source) -> Self {
        Self {
            kind: s.kind,
            title: s.title.clone(),
            at: s.at,
            conversation_id: s.conversation_id.clone(),
            message_id: None,
            quote: None,
            gone: false,
        }
    }
}

/// The `settings` source an edit adds (dn-memory `edit`).
fn edit_source(s: &Source) -> bool {
    s.kind == SourceKind::Settings && s.ref_id.starts_with("edit:")
}

/// The `settings` source keeping a changed or gone source adds (dn-memory `keep_source`).
fn kept_source(s: &Source) -> bool {
    s.kind == SourceKind::Settings && s.ref_id.starts_with("kept:")
}

/// The messages the source check reads (ADR-0046 §4.2), as the chats show them now. Each chat's
/// shown path is read once, without parsing content, and kept: one per command or turn,
/// shared by every memory it checks. Only a message whose quote is checked is read whole.
pub(crate) struct Messages<'a> {
    conn: &'a rusqlite::Connection,
    chats: HashMap<Id, Vec<dn_store::chat::Shown>>,
    /// How many chats were read, for tests.
    pub(crate) reads: usize,
}

/// A message source as the chat shows it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Look {
    Shown,
    Redacted,
    /// Removed, a version an edit or Retry hid, or not a stored message's id.
    Gone,
}

pub(crate) fn parse_id(s: &str) -> Option<Id> {
    serde_json::from_value(serde_json::Value::String(s.into())).ok()
}

impl<'a> Messages<'a> {
    pub(crate) fn new(conn: &'a rusqlite::Connection) -> Self {
        Self {
            conn,
            chats: HashMap::new(),
            reads: 0,
        }
    }

    /// The chat's shown messages, read once.
    fn chat(
        &mut self,
        conversation_id: Id,
    ) -> Result<&[dn_store::chat::Shown], dn_store::StoreError> {
        if !self.chats.contains_key(&conversation_id) {
            let shown = dn_store::chat::shown(self.conn, conversation_id)?;
            self.reads += 1;
            self.chats.insert(conversation_id, shown);
        }
        Ok(&self.chats[&conversation_id])
    }

    /// The chat a message source is in: the one it names, else the stored message's.
    fn conversation(&self, s: &Source, id: Id) -> Result<Option<Id>, dn_store::StoreError> {
        if let Some(c) = s.conversation_id.as_deref().and_then(parse_id) {
            return Ok(Some(c));
        }
        match dn_store::chat::get_message(self.conn, id) {
            Ok(m) => Ok(Some(m.conversation_id)),
            Err(dn_store::StoreError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn look(&mut self, s: &Source) -> Result<Look, dn_store::StoreError> {
        let Some(id) = parse_id(&s.ref_id) else {
            return Ok(Look::Gone);
        };
        let Some(conversation_id) = self.conversation(s, id)? else {
            return Ok(Look::Gone);
        };
        Ok(
            match self.chat(conversation_id)?.iter().find(|m| m.id == id) {
                None => Look::Gone,
                Some(m) if m.redacted => Look::Redacted,
                Some(_) => Look::Shown,
            },
        )
    }

    /// A message source's text now: `None` when it's gone, empty when it was redacted.
    pub(crate) fn now(&mut self, s: &Source) -> Result<Option<String>, dn_store::StoreError> {
        Ok(match self.look(s)? {
            Look::Gone => None,
            Look::Redacted => Some(String::new()),
            Look::Shown => parse_id(&s.ref_id)
                .map(|id| dn_store::chat::get_message(self.conn, id))
                .transpose()?
                .map(|m| m.text()),
        })
    }

    /// The source check of one memory, by its sources.
    pub(crate) fn check(
        &mut self,
        sources: &[Source],
    ) -> Result<mem::SourceCheck, dn_store::StoreError> {
        mem::check_sources(sources, |s| self.now(s))
    }

    /// A stamp of what the chat shows now: it changes with an edit, Retry, Regenerate, a
    /// version switch, a redaction or a delete. A frozen profile keeps its source chats'
    /// stamps and checks its sources again only when one moved.
    pub(crate) fn stamp(&mut self, conversation_id: Id) -> Result<String, dn_store::StoreError> {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for m in self.chat(conversation_id)? {
            h.update(format!("{}:{}:{};", m.id, m.redacted, m.updated_at).as_bytes());
        }
        Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
    }

    /// The chats a memory's message sources are in.
    pub(crate) fn chats_of(&self, sources: &[Source]) -> Result<Vec<Id>, dn_store::StoreError> {
        let mut out = Vec::new();
        for s in sources.iter().filter(|s| s.kind == SourceKind::Message) {
            if let Some(c) = parse_id(&s.ref_id)
                .map(|id| self.conversation(s, id))
                .transpose()?
                .flatten()
                && !out.contains(&c)
            {
                out.push(c);
            }
        }
        Ok(out)
    }
}

/// A source as Why shows it. A message's quote is shown only while the message is there and
/// not redacted; a redacted message's stored quote is cleared on the way (ADR-0022).
fn source_view(messages: &mut Messages<'_>, item_id: &str, s: &Source) -> IpcResult<SourceView> {
    let message = s.kind == SourceKind::Message;
    let look = if message {
        messages.look(s)?
    } else {
        Look::Shown
    };
    if look == Look::Redacted && s.quote.is_some() {
        mem::clear_quote(messages.conn, item_id, &s.ref_id)?;
    }
    Ok(SourceView {
        kind: s.kind,
        title: s.title.clone(),
        at: s.at,
        conversation_id: s.conversation_id.clone(),
        message_id: message.then(|| s.ref_id.clone()),
        quote: s
            .quote
            .as_ref()
            .filter(|_| look == Look::Shown)
            .map(|q| QuoteView {
                text: q.text.clone(),
                start: q.start,
                end: q.end,
            }),
        gone: look == Look::Gone,
    })
}

/// Clears the stored quotes of messages that were redacted (ADR-0022): the words mustn't
/// outlive the message. One statement over memory's sources and the store's messages (the app
/// composes both crates' tables, so it lives here). Run after an origin removal (after
/// dn-store's, in [`crate::origins::REMOVERS`]) and, through [`quotes_cleared`], in the same
/// transaction as Export, the undo copy a delete keeps and a restore from it. Redactions that
/// don't come with a removal (sync, a block send) are caught there; Why also hides and clears
/// them as it reads.
pub(crate) fn clear_redacted_quotes(conn: &rusqlite::Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE memory_sources SET quote = NULL, quote_start = NULL, quote_end = NULL
         WHERE kind = 'message' AND quote IS NOT NULL
           AND ref_id IN (SELECT id FROM store_messages WHERE redacted_at IS NOT NULL)",
        [],
    )
}

/// Runs `f` in one transaction with the redacted quotes cleared before it (what it reads or
/// copies) and after it (what it restores), so no redaction lands in between (#1819).
fn quotes_cleared<T>(db: &rusqlite::Connection, f: impl FnOnce() -> IpcResult<T>) -> IpcResult<T> {
    let sp = dn_store::savepoint(db, "memory_quotes").map_err(dn_store::StoreError::from)?;
    clear_redacted_quotes(db).map_err(dn_store::StoreError::from)?;
    let v = f()?;
    clear_redacted_quotes(db).map_err(dn_store::StoreError::from)?;
    sp.release().map_err(dn_store::StoreError::from)?;
    Ok(v)
}

/// [`clear_redacted_quotes`] after an origin removal.
pub fn remove_by_origin(
    conn: &rusqlite::Connection,
    _: &dn_core::origin::Removal,
) -> rusqlite::Result<usize> {
    clear_redacted_quotes(conn)
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryView {
    pub id: String,
    pub text: String,
    pub kind: Kind,
    pub subject: String,
    /// `account` or `project:<id>`.
    pub scope: String,
    pub scope_label: String,
    pub status: Status,
    /// A claim about its source, from someone else's content.
    pub third_party: bool,
    /// The person wrote or edited it (trust 3).
    pub said_by_you: bool,
    /// The person kept it (trust 2 or more).
    pub kept_by_you: bool,
    /// `user`, or `model:<id>@<prompt version>`.
    pub created_by: String,
    pub valid_from: i64,
    pub updated_at: i64,
    /// The first message source (else the first source), for the row's help line and tags.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<SourceView>,
    /// When the person edited it (the Edited tag): the item's edit date, else the date of
    /// the first edit for memories edited before that was kept.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edited_at: Option<i64>,
    /// When the person kept it after its source changed or went (the Kept tag).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kept_at: Option<i64>,
    /// Whether the words it came from are still there (ADR-0046 §4.2). A changed or gone
    /// source keeps it out of chats until the person keeps or deletes it.
    pub source_check: mem::SourceCheck,
}

#[derive(Clone, Debug, Serialize)]
pub struct MemoryList {
    pub items: Vec<MemoryView>,
    /// How many memories there are without the filters ("3 of 24 match").
    pub total: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct VersionView {
    pub text: String,
    pub kind: Kind,
    pub subject: String,
    pub valid_from: i64,
    pub valid_to: i64,
}

/// Why Almend remembers a memory.
#[derive(Clone, Debug, Serialize)]
pub struct WhyView {
    pub memory: MemoryView,
    pub sources: Vec<SourceView>,
    pub versions: Vec<VersionView>,
    pub valid_to: Option<i64>,
    pub last_used_at: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct MemoryFilter {
    pub query: Option<String>,
    pub kind: Option<Kind>,
    pub subject: Option<String>,
    /// `account` or `project:<id>`; none means Everywhere (the account and every project).
    pub scope: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct MemoryInput {
    pub text: String,
    pub kind: Kind,
    pub subject: String,
    pub scope: String,
}

/// What Undo needs.
#[derive(Clone, Debug, Serialize)]
pub struct Undoable {
    pub undo: Id,
    /// How many memories the action covered.
    pub count: usize,
}

/// What an Undo of Delete all couldn't bring back.
#[derive(Clone, Debug, Serialize)]
pub struct RestoredAll {
    pub left_out: usize,
}

// ---- scopes

/// The scopes this page works on: Everywhere, then each live project.
pub(crate) fn page_scopes(conn: &rusqlite::Connection) -> IpcResult<Vec<(Scope, String)>> {
    let mut out = vec![(Scope::Account, "Everywhere".to_owned())];
    for p in dn_store::project::list_projects(conn)? {
        out.push((Scope::Project(p.project.id.to_string()), p.project.name));
    }
    Ok(out)
}

/// A scope from the page, refused when it isn't the account or a live project: never an
/// add-on's, never an invented one.
pub(crate) fn checked_scope(conn: &rusqlite::Connection, s: &str) -> IpcResult<Scope> {
    let scope = Scope::parse(s)?;
    if matches!(scope, Scope::Addon(_)) {
        return Err(IpcError::invalid(
            "An add-on's memories are kept on the add-on's own page.",
        ));
    }
    if page_scopes(conn)?.iter().any(|(k, _)| *k == scope) {
        Ok(scope)
    } else {
        Err(IpcError::invalid("That project doesn't exist."))
    }
}

pub(crate) fn label(scopes: &[(Scope, String)], scope: &Scope) -> String {
    scopes
        .iter()
        .find(|(k, _)| k == scope)
        .map_or_else(|| "A deleted project".to_owned(), |(_, l)| l.clone())
}

fn view(
    messages: &mut Messages<'_>,
    scopes: &[(Scope, String)],
    it: &mem::Item,
) -> IpcResult<MemoryView> {
    let sources = mem::detail(messages.conn, &it.id)?
        .map(|d| d.sources)
        .unwrap_or_default();
    let first = sources
        .iter()
        .find(|s| s.kind == SourceKind::Message)
        .or_else(|| sources.iter().find(|s| !edit_source(s) && !kept_source(s)));
    let source = first
        .map(|s| source_view(messages, &it.id, s))
        .transpose()?;
    let edited_at = it
        .edited_at
        .or_else(|| sources.iter().find(|s| edit_source(s)).map(|s| s.at));
    let kept_at = sources.iter().find(|s| kept_source(s)).map(|s| s.at);
    let source_check = messages.check(&sources)?;
    Ok(MemoryView {
        id: it.id.clone(),
        text: it.text.clone(),
        kind: it.kind,
        subject: it.subject.clone(),
        scope: it.scope.to_string(),
        scope_label: label(scopes, &it.scope),
        status: it.status,
        third_party: it.third_party,
        said_by_you: it.trust == Trust::UserStated,
        kept_by_you: it.trust >= Trust::UserConfirmed,
        created_by: it.created_by.clone(),
        valid_from: it.valid_from,
        updated_at: it.updated_at,
        source,
        edited_at,
        kept_at,
        source_check,
    })
}

fn page_item(it: &mem::Item) -> bool {
    !matches!(it.scope, Scope::Addon(_))
}

// ---- reading

pub fn overview(state: &AppState) -> IpcResult<MemoryOverview> {
    let db = state.db()?;
    let s = mem::settings(&db, &Scope::Account)?;
    Ok(MemoryOverview {
        enabled: s.enabled,
        remember_automatically: s.remember_automatically,
        from_paid_models: crate::settings::load(&db)?.memory_from_paid_models,
        scopes: page_scopes(&db)?
            .into_iter()
            .map(|(k, label)| ScopeView {
                scope: k.to_string(),
                label,
            })
            .collect(),
    })
}

fn listed(
    conn: &rusqlite::Connection,
    f: &MemoryFilter,
    scopes: &[Scope],
) -> IpcResult<Vec<mem::Item>> {
    let query = f
        .query
        .as_deref()
        .map(|q| q.chars().take(MAX_QUERY).collect::<String>());
    let mut out = Vec::new();
    for scope in scopes {
        out.extend(mem::list(
            conn,
            &mem::Filter {
                status: Some(Status::Active),
                kind: f.kind,
                subject: f.subject.clone(),
                scope: Some(scope.clone()),
                query: query.clone(),
            },
        )?);
    }
    out.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| b.id.cmp(&a.id))
    });
    Ok(out)
}

pub fn list(state: &AppState, f: &MemoryFilter) -> IpcResult<MemoryList> {
    let db = state.db()?;
    let all = page_scopes(&db)?;
    let wanted: Vec<Scope> = match &f.scope {
        Some(s) => vec![checked_scope(&db, s)?],
        None => all.iter().map(|(k, _)| k.clone()).collect(),
    };
    let everything: Vec<Scope> = all.iter().map(|(k, _)| k.clone()).collect();
    let total = listed(&db, &MemoryFilter::default(), &everything)?.len();
    let mut messages = Messages::new(&db);
    let items = listed(&db, f, &wanted)?
        .iter()
        .map(|it| view(&mut messages, &all, it))
        .collect::<IpcResult<Vec<_>>>()?;
    Ok(MemoryList { items, total })
}

/// The suggestions waiting, newest first.
pub fn pending(state: &AppState) -> IpcResult<Vec<MemoryView>> {
    let db = state.db()?;
    let all = page_scopes(&db)?;
    let mut messages = Messages::new(&db);
    mem::pending(&db)?
        .iter()
        .filter(|d| page_item(&d.item))
        .map(|d| view(&mut messages, &all, &d.item))
        .collect()
}

pub fn why(state: &AppState, id: &str) -> IpcResult<WhyView> {
    let db = state.db()?;
    let all = page_scopes(&db)?;
    let d = mem::detail(&db, id)?
        .filter(|d| page_item(&d.item))
        .ok_or_else(|| IpcError::new("not_found", "That memory doesn't exist any more."))?;
    let mut messages = Messages::new(&db);
    Ok(WhyView {
        memory: view(&mut messages, &all, &d.item)?,
        // An edit or a keep is shown as a tag, not as a source.
        sources: d
            .sources
            .iter()
            .filter(|s| !edit_source(s) && !kept_source(s))
            .map(|s| source_view(&mut messages, id, s))
            .collect::<IpcResult<_>>()?,
        versions: d
            .versions
            .iter()
            .map(|v| VersionView {
                text: v.text.clone(),
                kind: v.kind,
                subject: v.subject.clone(),
                valid_from: v.valid_from,
                valid_to: v.valid_to,
            })
            .collect(),
        valid_to: d.item.valid_to,
        last_used_at: d.item.last_used_at,
    })
}

// ---- changing

/// An item the page may change: not an add-on's.
fn own(conn: &rusqlite::Connection, id: &str) -> IpcResult<mem::Item> {
    mem::get(conn, id)?
        .filter(page_item)
        .ok_or_else(|| IpcError::new("not_found", "That memory doesn't exist any more."))
}

pub fn set_settings(
    state: &AppState,
    enabled: bool,
    remember_automatically: bool,
    from_paid_models: bool,
) -> IpcResult<MemoryOverview> {
    {
        let db = state.db()?;
        let mut app = crate::settings::load(&db)?;
        if app.memory_from_paid_models != from_paid_models {
            app.memory_from_paid_models = from_paid_models;
            crate::settings::save(&db, &app)?;
        }
        let old = mem::settings(&db, &Scope::Account)?;
        mem::set_settings(
            &db,
            &Scope::Account,
            mem::Settings {
                enabled,
                remember_automatically,
                ..old
            },
        )?;
    }
    overview(state)
}

pub fn add(state: &AppState, input: MemoryInput) -> IpcResult<MemoryView> {
    let db = state.db()?;
    let scope = checked_scope(&db, &input.scope)?;
    let it = mem::add_user(&db, scope, input.kind, &input.subject, &input.text, None)?;
    view(&mut Messages::new(&db), &page_scopes(&db)?, &it)
}

pub fn edit(state: &AppState, id: &str, input: MemoryInput) -> IpcResult<MemoryView> {
    let db = state.db()?;
    own(&db, id)?;
    let scope = checked_scope(&db, &input.scope)?;
    let it = mem::edit(
        &db,
        id,
        mem::Edit {
            text: input.text,
            kind: input.kind,
            subject: input.subject,
            scope,
        },
    )?;
    // The old text goes from every chat's frozen profile now, not at its next turn (#346).
    crate::chat_profile::forget_item(&db, id)
        .map_err(|e| IpcError::new("memory", format!("Couldn't update the chats' memory: {e}")))?;
    view(&mut Messages::new(&db), &page_scopes(&db)?, &it)
}

pub fn keep(state: &AppState, id: &str) -> IpcResult<MemoryView> {
    let db = state.db()?;
    own(&db, id)?;
    let it = mem::keep(&db, id)?;
    view(&mut Messages::new(&db), &page_scopes(&db)?, &it)
}

/// Keep a memory whose source changed or went: it's used in chats again (ADR-0046 §4.2).
pub fn keep_source(state: &AppState, id: &str) -> IpcResult<MemoryView> {
    let db = state.db()?;
    own(&db, id)?;
    let mut messages = Messages::new(&db);
    let it = mem::keep_source(&db, id, |s| messages.now(s))?;
    view(&mut messages, &page_scopes(&db)?, &it)
}

// ---- Undo

pub(crate) enum Held {
    Memory(Box<mem::Deleted>),
    All(Box<mem::DeletedAll>),
    Dismissed(Vec<String>),
    Entity(Box<mem::map::DeletedEntity>),
    Merge(Box<mem::map::Merged>),
}

static HELD: LazyLock<Mutex<HashMap<Id, (Held, Instant)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn held() -> MutexGuard<'static, HashMap<Id, (Held, Instant)>> {
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

pub(crate) fn hold(what: Held) -> Id {
    let token = Id::new();
    let mut h = held();
    h.retain(|_, (_, at)| at.elapsed() < UNDO_WINDOW);
    h.insert(token, (what, Instant::now()));
    token
}

pub(crate) fn take(undo: Id) -> IpcResult<Held> {
    let mut h = held();
    h.retain(|_, (_, at)| at.elapsed() < UNDO_WINDOW);
    h.remove(&undo)
        .map(|(h, _)| h)
        .ok_or_else(|| IpcError::new("expired", "That can no longer be undone."))
}

/// Whether content with these origins may come back: none is revoked or past its rule.
/// Whether a memory scope still exists: the account always, a project until it's deleted.
/// An add-on's own entities never go through Delete all.
pub(crate) fn scope_exists(db: &rusqlite::Connection, s: &mem::Scope) -> bool {
    match s {
        mem::Scope::Account | mem::Scope::Addon(_) => true,
        mem::Scope::Project(p) => dn_store::project::list_projects(db)
            .is_ok_and(|ps| ps.iter().any(|x| x.project.id.to_string() == *p)),
    }
}

pub(crate) fn allowed<'a>(
    conn: &'a rusqlite::Connection,
    settings: &'a crate::settings::Settings,
) -> impl Fn(&dn_core::origin::Origins) -> bool + 'a {
    move |o| {
        dn_store::retention::still_allowed(conn, o, |id| crate::origins::rule_for(settings, id))
            .unwrap_or(false)
    }
}

pub fn delete(state: &AppState, id: &str) -> IpcResult<Undoable> {
    let db = state.db()?;
    own(&db, id)?;
    // With every chat's frozen copy of it (#346); the undo copy never keeps a redacted
    // message's words.
    let d = quotes_cleared(&db, || {
        crate::chat_profile::delete_memory(&db, id)
            .map_err(|e| IpcError::new("memory", format!("Couldn't delete the memory: {e}")))
    })?;
    Ok(Undoable {
        undo: hold(Held::Memory(Box::new(d))),
        count: 1,
    })
}

pub fn restore(state: &AppState, undo: Id) -> IpcResult<MemoryView> {
    let Held::Memory(d) = take(undo)? else {
        return Err(IpcError::new("expired", "That can no longer be undone."));
    };
    let settings = state.settings()?;
    let db = state.db()?;
    // A message can be redacted while the undo copy waits.
    quotes_cleared(&db, || Ok(mem::restore(&db, &d, allowed(&db, &settings))?))?;
    view(&mut Messages::new(&db), &page_scopes(&db)?, &d.detail.item)
}

pub fn delete_all(state: &AppState) -> IpcResult<Undoable> {
    let db = state.db()?;
    let all = quotes_cleared(&db, || {
        let all = mem::delete_all_memories(&db)?;
        // And every chat's frozen copy (#346).
        crate::chat_profile::delete_all(&db).map_err(|e| {
            IpcError::new("memory", format!("Couldn't clear the chats' memory: {e}"))
        })?;
        Ok(all)
    })?;
    let count = all.items.len();
    Ok(Undoable {
        undo: hold(Held::All(Box::new(all))),
        count,
    })
}

pub fn restore_all(state: &AppState, undo: Id) -> IpcResult<RestoredAll> {
    let Held::All(all) = take(undo)? else {
        return Err(IpcError::new("expired", "That can no longer be undone."));
    };
    let settings = state.settings()?;
    let db = state.db()?;
    let r = quotes_cleared(&db, || {
        Ok(mem::restore_all(&db, &all, allowed(&db, &settings), |s| {
            scope_exists(&db, s)
        })?)
    })?;
    Ok(RestoredAll {
        left_out: r.left_out_items.len()
            + r.map.left_out_entities.len()
            + r.map.left_out_aliases.len()
            + r.map.left_out_links.len()
            + r.map.left_out_removals,
    })
}

pub fn dismiss(state: &AppState, id: &str) -> IpcResult<Undoable> {
    let db = state.db()?;
    own(&db, id)?;
    mem::dismiss(&db, id)?;
    Ok(Undoable {
        undo: hold(Held::Dismissed(vec![id.to_owned()])),
        count: 1,
    })
}

pub fn dismiss_all(state: &AppState) -> IpcResult<Undoable> {
    let db = state.db()?;
    // Only this page's suggestions: never an add-on's.
    let ids: Vec<String> = mem::pending(&db)?
        .into_iter()
        .filter(|d| page_item(&d.item))
        .map(|d| d.item.id)
        .collect();
    for id in &ids {
        mem::dismiss(&db, id)?;
    }
    let count = ids.len();
    Ok(Undoable {
        undo: hold(Held::Dismissed(ids)),
        count,
    })
}

pub fn undo_dismiss(state: &AppState, undo: Id) -> IpcResult<usize> {
    let Held::Dismissed(ids) = take(undo)? else {
        return Err(IpcError::new("expired", "That can no longer be undone."));
    };
    let db = state.db()?;
    for id in &ids {
        mem::undo_dismiss(&db, id)?;
    }
    Ok(ids.len())
}

// ---- export

/// Everything this page shows, as JSON: memories of the account and the projects with their
/// sources and earlier versions, and the people, organisations and projects. Never an
/// add-on's.
pub fn export_json(state: &AppState) -> IpcResult<serde_json::Value> {
    let db = state.db()?;
    // The clear is its own short write; the export is read in a read transaction, so a big
    // one doesn't hold the write lock (#1823). A message redacted between the two is seen
    // redacted by the read, which leaves its quote out.
    clear_redacted_quotes(&db).map_err(dn_store::StoreError::from)?;
    let tx = db
        .unchecked_transaction()
        .map_err(dn_store::StoreError::from)?;
    let v = export_from(&db)?;
    tx.commit().map_err(dn_store::StoreError::from)?;
    Ok(v)
}

/// The quoted messages that are redacted now: their quotes are never handed on.
fn redacted_quoted(db: &rusqlite::Connection) -> rusqlite::Result<HashSet<String>> {
    db.prepare(
        "SELECT ref_id FROM memory_sources WHERE kind = 'message' AND quote IS NOT NULL
           AND ref_id IN (SELECT id FROM store_messages WHERE redacted_at IS NOT NULL)",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

fn export_from(db: &rusqlite::Connection) -> IpcResult<serde_json::Value> {
    let scopes: Vec<Scope> = page_scopes(db)?.into_iter().map(|(k, _)| k).collect();
    let redacted = redacted_quoted(db).map_err(dn_store::StoreError::from)?;
    let mut items = Vec::new();
    for status in [Status::Active, Status::Pending, Status::Superseded] {
        for scope in &scopes {
            for it in mem::list(
                db,
                &mem::Filter {
                    status: Some(status),
                    scope: Some(scope.clone()),
                    ..Default::default()
                },
            )? {
                items.extend(mem::detail(db, &it.id)?.map(|mut d| {
                    for s in &mut d.sources {
                        if s.kind == mem::SourceKind::Message && redacted.contains(&s.ref_id) {
                            s.quote = None;
                        }
                    }
                    d
                }));
            }
        }
    }
    items.sort_by(|a, b| (a.item.created_at, &a.item.id).cmp(&(b.item.created_at, &b.item.id)));
    let mut entities = Vec::new();
    for scope in &scopes {
        for e in mem::map::list_entities(
            db,
            &mem::map::EntityFilter {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )? {
            entities.extend(mem::map::entity(db, &e.id)?);
        }
    }
    Ok(serde_json::json!({
        "format": "almend.memories.v1",
        "items": items,
        "entities": entities,
    }))
}

// ---- commands

#[tauri::command]
pub async fn get_memory(state: AppStateRef<'_>) -> IpcResult<MemoryOverview> {
    blocking(&state, |s| overview(s)).await
}

#[tauri::command]
pub async fn set_memory_settings(
    state: AppStateRef<'_>,
    enabled: bool,
    remember_automatically: bool,
    from_paid_models: bool,
) -> IpcResult<MemoryOverview> {
    blocking(&state, move |s| {
        set_settings(s, enabled, remember_automatically, from_paid_models)
    })
    .await
}

#[tauri::command]
pub async fn list_memories(state: AppStateRef<'_>, filter: MemoryFilter) -> IpcResult<MemoryList> {
    blocking(&state, move |s| list(s, &filter)).await
}

#[tauri::command]
pub async fn list_pending_memories(state: AppStateRef<'_>) -> IpcResult<Vec<MemoryView>> {
    blocking(&state, |s| pending(s)).await
}

#[tauri::command]
pub async fn memory_why(state: AppStateRef<'_>, id: String) -> IpcResult<WhyView> {
    blocking(&state, move |s| why(s, &id)).await
}

#[tauri::command]
pub async fn add_memory(state: AppStateRef<'_>, input: MemoryInput) -> IpcResult<MemoryView> {
    blocking(&state, move |s| add(s, input)).await
}

#[tauri::command]
pub async fn edit_memory(
    state: AppStateRef<'_>,
    id: String,
    input: MemoryInput,
) -> IpcResult<MemoryView> {
    blocking(&state, move |s| edit(s, &id, input)).await
}

#[tauri::command]
pub async fn keep_memory(state: AppStateRef<'_>, id: String) -> IpcResult<MemoryView> {
    blocking(&state, move |s| keep(s, &id)).await
}

#[tauri::command]
pub async fn keep_memory_source(state: AppStateRef<'_>, id: String) -> IpcResult<MemoryView> {
    blocking(&state, move |s| keep_source(s, &id)).await
}

#[tauri::command]
pub async fn dismiss_memory(state: AppStateRef<'_>, id: String) -> IpcResult<Undoable> {
    blocking(&state, move |s| dismiss(s, &id)).await
}

#[tauri::command]
pub async fn dismiss_all_memories(state: AppStateRef<'_>) -> IpcResult<Undoable> {
    blocking(&state, |s| dismiss_all(s)).await
}

#[tauri::command]
pub async fn undo_dismiss_memories(state: AppStateRef<'_>, undo: Id) -> IpcResult<usize> {
    blocking(&state, move |s| undo_dismiss(s, undo)).await
}

#[tauri::command]
pub async fn delete_memory(state: AppStateRef<'_>, id: String) -> IpcResult<Undoable> {
    blocking(&state, move |s| delete(s, &id)).await
}

#[tauri::command]
pub async fn restore_memory(state: AppStateRef<'_>, undo: Id) -> IpcResult<MemoryView> {
    blocking(&state, move |s| restore(s, undo)).await
}

#[tauri::command]
pub async fn delete_all_memories(state: AppStateRef<'_>) -> IpcResult<Undoable> {
    blocking(&state, |s| delete_all(s)).await
}

#[tauri::command]
pub async fn restore_all_memories(state: AppStateRef<'_>, undo: Id) -> IpcResult<RestoredAll> {
    blocking(&state, move |s| restore_all(s, undo)).await
}

/// Asks where to save, then writes the export there. `None` when the person cancelled.
#[tauri::command]
pub async fn export_memories(
    app: tauri::AppHandle,
    window: tauri::Window,
    state: AppStateRef<'_>,
) -> IpcResult<Option<String>> {
    let json = blocking(&state, |s| export_json(s)).await?;
    let Some(path) = crate::export_file::ask_save_path(
        &app,
        &window,
        "Export memories",
        "almend-memories.json",
        "JSON",
        &["json"],
    )
    .await?
    else {
        return Ok(None);
    };
    let text = serde_json::to_string_pretty(&json)
        .map_err(|_| IpcError::new("internal", "Couldn't write the export."))?;
    crate::export_file::write_private(&path, text.as_bytes()).map_err(|e| {
        tracing::warn!("memory export: {e}");
        IpcError::new(
            "io",
            "Couldn't save the file. Choose another place and try again.",
        )
    })?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::origin::Origins;

    fn state() -> (std::sync::Arc<AppState>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-memory-page-{}", Id::new()));
        let st = AppState::open_for_tests_with_agent(&dir.join("db.sqlite3")).unwrap();
        (st, dir)
    }

    fn input(text: &str, scope: &str) -> MemoryInput {
        MemoryInput {
            text: text.into(),
            kind: Kind::Preference,
            subject: "About you".into(),
            scope: scope.into(),
        }
    }

    fn suggestion(text: &str) -> mem::Suggestion {
        mem::Suggestion {
            scope: Scope::Account,
            kind: Kind::Fact,
            subject: "Trip".into(),
            text: text.into(),
            third_party: false,
            created_by: "model:test@1".into(),
            sources: vec![Source {
                kind: SourceKind::Message,
                ref_id: "m1".into(),
                conversation_id: Some("c1".into()),
                title: "Trip to Lisbon".into(),
                at: 1,
                quote: None,
            }],
            origins: Origins::new(),
        }
    }

    #[test]
    fn why_gives_the_message_and_quote_and_says_when_the_message_is_gone() {
        let (st, dir) = state();
        let (kept, gone) = {
            let db = st.db().unwrap();
            let conv = dn_store::chat::create_conversation(&db, "Trip to Lisbon").unwrap();
            let m = dn_store::chat::add_message(
                &db,
                conv.id,
                dn_store::chat::NewMessage::user_text("I always fly from Hamburg."),
            )
            .unwrap();
            let quoted = |ref_id: String| {
                let mut s = suggestion("Flies from Hamburg");
                s.sources[0].ref_id = ref_id;
                s.sources[0].conversation_id = Some(conv.id.to_string());
                s.sources[0].quote = Some(mem::Quote {
                    text: "I always fly from Hamburg".into(),
                    start: 0,
                    end: 25,
                });
                mem::suggest(&db, s).unwrap()
            };
            (quoted(m.id.to_string()), quoted(Id::new().to_string()))
        };
        let w = why(&st, &kept.id).unwrap();
        let s = &w.sources[0];
        assert!(!s.gone);
        assert_eq!(
            s.message_id.as_deref(),
            Some(kept_ref(&st, &kept.id).as_str())
        );
        assert_eq!(
            s.quote.as_ref().map(|q| (q.text.as_str(), q.start, q.end)),
            Some(("I always fly from Hamburg", 0, 25))
        );
        assert!(
            w.memory
                .source
                .as_ref()
                .is_some_and(|s| !s.gone && s.quote.is_some())
        );
        // A message Regenerate removed: Source gone, on Why and on the row.
        let w = why(&st, &gone.id).unwrap();
        assert!(w.sources[0].gone);
        assert!(w.memory.source.as_ref().is_some_and(|s| s.gone));
        assert_eq!(
            why(&st, &kept.id).unwrap().memory.source_check,
            mem::SourceCheck::Found
        );
        assert_eq!(w.memory.source_check, mem::SourceCheck::Gone);
        // Kept by the person: no longer flagged, its quote cleared, the keep not listed.
        {
            let db = st.db().unwrap();
            mem::keep(&db, &gone.id).unwrap();
        }
        let k = keep_source(&st, &gone.id).unwrap();
        assert_eq!(k.source_check, mem::SourceCheck::Found);
        assert!(k.kept_at.is_some());
        let w = why(&st, &gone.id).unwrap();
        assert_eq!(w.sources.len(), 1);
        assert!(w.sources[0].quote.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A suggestion quoting `quote` from message `m` of chat `conv`.
    fn quoting(db: &rusqlite::Connection, conv: Id, m: Id, text: &str, quote: &str) -> mem::Item {
        let mut s = suggestion(text);
        s.sources[0].ref_id = m.to_string();
        s.sources[0].conversation_id = Some(conv.to_string());
        s.sources[0].quote = Some(mem::Quote {
            text: quote.into(),
            start: 0,
            end: u32::try_from(quote.len()).unwrap(),
        });
        mem::suggest(db, s).unwrap()
    }

    #[test]
    fn a_hidden_version_reads_as_gone_on_the_list_and_why_until_its_chosen_again() {
        let (st, dir) = state();
        let (it, m, conv) = {
            let db = st.db().unwrap();
            dn_store::chat::set_versions_on(&db, true).unwrap();
            let conv = dn_store::chat::create_conversation(&db, "Trip").unwrap().id;
            let m = dn_store::chat::add_message(
                &db,
                conv,
                dn_store::chat::NewMessage::user_text("I always fly from Hamburg."),
            )
            .unwrap();
            let it = quoting(
                &db,
                conv,
                m.id,
                "Flies from Hamburg",
                "I always fly from Hamburg",
            );
            mem::keep(&db, &it.id).unwrap();
            dn_store::chat::edit_message(
                &db,
                conv,
                m.id,
                dn_store::chat::NewMessage::user_text("I always fly from Bremen."),
            )
            .unwrap();
            (it, m, conv)
        };
        let row = |st: &AppState| {
            list(st, &MemoryFilter::default())
                .unwrap()
                .items
                .into_iter()
                .find(|v| v.id == it.id)
                .unwrap()
        };
        assert_eq!(row(&st).source_check, mem::SourceCheck::Gone);
        let w = why(&st, &it.id).unwrap();
        assert!(w.sources[0].gone && w.sources[0].quote.is_none());
        // Choosing the old version again: found, and its quote shown.
        {
            let db = st.db().unwrap();
            dn_store::chat::choose_version(&db, conv, m.id).unwrap();
        }
        assert_eq!(row(&st).source_check, mem::SourceCheck::Found);
        let w = why(&st, &it.id).unwrap();
        assert!(!w.sources[0].gone && w.sources[0].quote.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn checking_many_memories_reads_each_chat_once() {
        let (st, dir) = state();
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "Trip").unwrap().id;
        let mut items = Vec::new();
        for said in [
            "I fly from Hamburg.",
            "I like window seats.",
            "I travel light.",
        ] {
            let m =
                dn_store::chat::add_message(&db, conv, dn_store::chat::NewMessage::user_text(said))
                    .unwrap();
            let it = quoting(&db, conv, m.id, said, said.trim_end_matches('.'));
            mem::keep(&db, &it.id).unwrap();
            items.push(it);
        }
        let all = page_scopes(&db).unwrap();
        let mut messages = Messages::new(&db);
        for it in &items {
            let v = view(&mut messages, &all, it).unwrap();
            assert_eq!(v.source_check, mem::SourceCheck::Found);
        }
        assert_eq!(messages.reads, 1);
        // The profile's check shares one too.
        let mut messages = Messages::new(&db);
        let flagged = crate::chat_profile::flagged(&db, &mut messages, &[Scope::Account]).unwrap();
        assert!(flagged.is_empty());
        assert_eq!(messages.reads, 1);
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_redacted_messages_quote_isnt_shown_and_is_cleared() {
        let (st, dir) = state();
        let (a, b) = {
            let db = st.db().unwrap();
            let conv = dn_store::chat::create_conversation(&db, "Trip").unwrap().id;
            let m = dn_store::chat::add_message(
                &db,
                conv,
                dn_store::chat::NewMessage::user_text("I always fly from Hamburg."),
            )
            .unwrap();
            let a = quoting(
                &db,
                conv,
                m.id,
                "Flies from Hamburg",
                "I always fly from Hamburg",
            );
            let b = quoting(&db, conv, m.id, "Flies a lot", "I always fly");
            db.execute(
                "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
                [m.id.to_string()],
            )
            .unwrap();
            (a, b)
        };
        // Why doesn't show it, and clears it on the way.
        let w = why(&st, &a.id).unwrap();
        assert!(!w.sources[0].gone);
        assert!(w.sources[0].quote.is_none());
        assert_eq!(w.memory.source_check, mem::SourceCheck::Changed);
        let stored = |id: &str| {
            let db = st.db().unwrap();
            mem::detail(&db, id).unwrap().unwrap().sources[0]
                .quote
                .clone()
        };
        assert!(stored(&a.id).is_none());
        // A removal clears the rest at once (ADR-0022), without Why being opened.
        assert!(stored(&b.id).is_some());
        {
            let db = st.db().unwrap();
            let removal = dn_core::origin::Removal::Revoke {
                origin: dn_core::origin::OriginId::new("mcp:gmail").unwrap(),
                up_to_generation: 1,
            };
            assert_eq!(remove_by_origin(&db, &removal).unwrap(), 1);
        }
        assert!(stored(&b.id).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_quote_of_a_message_sync_redacted_isnt_exported_or_kept_for_undo() {
        let (st, dir) = state();
        let it = {
            let db = st.db().unwrap();
            let conv = dn_store::chat::create_conversation(&db, "Trip").unwrap().id;
            // From mail: only content from a connected service can be redacted by sync.
            let gmail = dn_core::origin::OriginId::new("mcp:gmail").unwrap();
            let stamp = dn_store::retention::stamp(&db, &gmail).unwrap();
            let m = dn_store::chat::add_message(
                &db,
                conv,
                dn_store::chat::NewMessage::user_text("I always fly from Hamburg.")
                    .with_origins(dn_core::origin::Origins::one(gmail, stamp)),
            )
            .unwrap();
            let it = quoting(
                &db,
                conv,
                m.id,
                "Flies from Hamburg",
                "I always fly from Hamburg",
            );
            mem::keep(&db, &it.id).unwrap();
            // Another device redacted it; the redaction arrives by sync, with no removal here.
            let mut row = dn_store::sync_rows::message(&db, &m.id.to_string())
                .unwrap()
                .unwrap();
            row.content =
                serde_json::json!([{ "type": "text", "text": dn_core::origin::MARKER_REVOKED }])
                    .to_string();
            row.redacted_at = Some(9);
            dn_store::sync_rows::insert_message(&db, &row, None).unwrap();
            assert_eq!(dn_store::chat::is_redacted(&db, m.id).unwrap(), Some(true));
            it
        };
        let exported = export_json(&st).unwrap().to_string();
        assert!(exported.contains("Flies from Hamburg"));
        assert!(
            !exported.contains("I always fly from Hamburg"),
            "{exported}"
        );
        // Nor does the undo copy of a delete bring it back.
        let d = delete(&st, &it.id).unwrap();
        restore(&st, d.undo).unwrap();
        let db = st.db().unwrap();
        assert!(
            mem::detail(&db, &it.id).unwrap().unwrap().sources[0]
                .quote
                .is_none()
        );
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_removal_through_the_removers_clears_the_quotes_of_the_messages_it_redacted() {
        use dn_core::origin::{OriginId, Origins};
        let (st, dir) = state();
        let gmail = OriginId::new("mcp:gmail").unwrap();
        let it = {
            let db = st.db().unwrap();
            let conv = dn_store::chat::create_conversation(&db, "Mail").unwrap().id;
            let stamp = dn_store::retention::stamp(&db, &gmail).unwrap();
            let m = dn_store::chat::add_message(
                &db,
                conv,
                dn_store::chat::NewMessage::user_text("My flight is on Friday.")
                    .with_origins(Origins::one(gmail.clone(), stamp)),
            )
            .unwrap();
            quoting(&db, conv, m.id, "Flies on Friday", "My flight is on Friday")
        };
        {
            let mut db = st.db().unwrap();
            let removal = dn_store::retention::revoke(&db, &gmail).unwrap();
            dn_store::retention::run(&mut db, &removal, crate::origins::REMOVERS).unwrap();
        }
        let db = st.db().unwrap();
        let d = mem::detail(&db, &it.id).unwrap().unwrap();
        assert!(
            d.sources[0].quote.is_none(),
            "dn-store redacted it first, then memory cleared it"
        );
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A kept memory quoting a stored message, and that message's id.
    fn quoted_memory(st: &AppState) -> (mem::Item, Id) {
        let db = st.db().unwrap();
        let conv = dn_store::chat::create_conversation(&db, "Trip").unwrap().id;
        let m = dn_store::chat::add_message(
            &db,
            conv,
            dn_store::chat::NewMessage::user_text("I always fly from Hamburg."),
        )
        .unwrap();
        let it = quoting(
            &db,
            conv,
            m.id,
            "Flies from Hamburg",
            "I always fly from Hamburg",
        );
        mem::keep(&db, &it.id).unwrap();
        (it, m.id)
    }

    fn redact(st: &AppState, m: Id) {
        st.db()
            .unwrap()
            .execute(
                "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
                [m.to_string()],
            )
            .unwrap();
    }

    fn stored_quote(st: &AppState, id: &str) -> Option<mem::Quote> {
        let db = st.db().unwrap();
        mem::detail(&db, id).unwrap().unwrap().sources[0]
            .quote
            .clone()
    }

    #[test]
    fn delete_all_keeps_no_redacted_quote_for_undo_and_restore_all_brings_none_back() {
        let (st, dir) = state();
        let (it, m) = quoted_memory(&st);
        redact(&st, m);
        let d = delete_all(&st).unwrap();
        // The undo copy itself holds no quote.
        let Held::All(all) = take(d.undo).unwrap() else {
            panic!("not the copy of everything")
        };
        assert!(
            all.items
                .iter()
                .all(|i| i.detail.sources.iter().all(|s| s.quote.is_none()))
        );
        let undo = hold(Held::All(all));
        restore_all(&st, undo).unwrap();
        assert!(stored_quote(&st, &it.id).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_message_redacted_while_the_undo_copy_waits_doesnt_get_its_quote_back() {
        let (st, dir) = state();
        let (it, m) = quoted_memory(&st);
        let d = delete(&st, &it.id).unwrap();
        // Redacted after the delete: the copy still has the quote.
        redact(&st, m);
        restore(&st, d.undo).unwrap();
        assert!(stored_quote(&st, &it.id).is_none());
        // The same for everything.
        let (it, m) = quoted_memory(&st);
        let d = delete_all(&st).unwrap();
        redact(&st, m);
        restore_all(&st, d.undo).unwrap();
        assert!(stored_quote(&st, &it.id).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_clear_is_one_statement_over_redacted_messages_only() {
        let (st, dir) = state();
        let (a, m) = quoted_memory(&st);
        let (b, _) = quoted_memory(&st);
        // A file source that happens to share the message's id isn't a message.
        let (c, _) = quoted_memory(&st);
        let db = st.db().unwrap();
        db.execute(
            "UPDATE memory_sources SET kind = 'file', ref_id = ?2 WHERE item_id = ?1",
            rusqlite::params![c.id, m.to_string()],
        )
        .unwrap();
        drop(db);
        redact(&st, m);
        assert_eq!(clear_redacted_quotes(&st.db().unwrap()).unwrap(), 1);
        let row = |id: &str| -> (Option<String>, Option<i64>, Option<i64>) {
            st.db()
                .unwrap()
                .query_row(
                    "SELECT quote, quote_start, quote_end FROM memory_sources WHERE item_id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap()
        };
        assert_eq!(row(&a.id), (None, None, None));
        assert!(row(&b.id).0.is_some());
        assert!(row(&c.id).0.is_some() && row(&c.id).1.is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn export_reads_a_message_redacted_after_the_clear_as_redacted() {
        let (st, dir) = state();
        let (_, m) = quoted_memory(&st);
        // Redacted after the clear ran: the read leaves the quote out anyway.
        redact(&st, m);
        let json = export_from(&st.db().unwrap()).unwrap().to_string();
        assert!(!json.contains("I always fly from Hamburg"), "{json}");
        assert!(json.contains("Flies from Hamburg"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quotes_cleared_rolls_back_whole_and_nests_in_an_open_transaction() {
        let (st, dir) = state();
        let (a, m) = quoted_memory(&st);
        redact(&st, m);
        let db = st.db().unwrap();
        // A failing step undoes its own writes and the clear, and leaves autocommit.
        let r: IpcResult<()> = quotes_cleared(&db, || {
            db.execute(
                "UPDATE memory_items SET text = 'changed' WHERE id = ?1",
                [&a.id],
            )
            .unwrap();
            Err(IpcError::new("memory", "failed"))
        });
        assert!(r.is_err());
        assert!(db.is_autocommit());
        assert_eq!(
            mem::get(&db, &a.id).unwrap().unwrap().text,
            "Flies from Hamburg"
        );
        assert!(
            mem::detail(&db, &a.id).unwrap().unwrap().sources[0]
                .quote
                .is_some()
        );
        // Inside a caller's transaction it's a savepoint: the caller decides.
        let outer = dn_store::savepoint(&db, "caller").unwrap();
        quotes_cleared(&db, || Ok(())).unwrap();
        assert!(!db.is_autocommit());
        assert!(
            mem::detail(&db, &a.id).unwrap().unwrap().sources[0]
                .quote
                .is_none()
        );
        outer.rollback().unwrap();
        assert!(db.is_autocommit());
        assert!(
            mem::detail(&db, &a.id).unwrap().unwrap().sources[0]
                .quote
                .is_some()
        );
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn kept_ref(st: &AppState, id: &str) -> String {
        let db = st.db().unwrap();
        mem::detail(&db, id).unwrap().unwrap().sources[0]
            .ref_id
            .clone()
    }

    #[test]
    fn an_edited_memory_shows_when_and_its_edit_isnt_listed_as_a_source() {
        let (st, dir) = state();
        let it = {
            let db = st.db().unwrap();
            mem::suggest(&db, suggestion("Flies from Hamburg")).unwrap()
        };
        assert_eq!(why(&st, &it.id).unwrap().memory.edited_at, None);
        let e = edit(&st, &it.id, input("Flies from Bremen", "account")).unwrap();
        assert!(e.edited_at.is_some());
        let w = why(&st, &it.id).unwrap();
        assert_eq!(w.memory.edited_at, e.edited_at);
        assert!(
            w.sources.iter().all(|s| s.kind == SourceKind::Message),
            "{:?}",
            w.sources
        );
        // Edited before the date was kept: the first edit's source gives it.
        {
            let db = st.db().unwrap();
            db.execute(
                "UPDATE memory_items SET edited_at = NULL WHERE id = ?1",
                [&it.id],
            )
            .unwrap();
            db.execute(
                "UPDATE memory_sources SET at = 42 WHERE item_id = ?1 AND kind = 'settings'",
                [&it.id],
            )
            .unwrap();
        }
        assert_eq!(why(&st, &it.id).unwrap().memory.edited_at, Some(42));
        let listed = list(&st, &MemoryFilter::default()).unwrap();
        assert_eq!(
            listed
                .items
                .iter()
                .find(|m| m.id == it.id)
                .unwrap()
                .edited_at,
            Some(42)
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_page_never_lists_exports_or_changes_an_addons_memory() {
        let (st, dir) = state();
        add(&st, input("Prefers metric units", "account")).unwrap();
        let addon = {
            let db = st.db().unwrap();
            mem::addon_add(&db, "notes", "Its own thing", &[], Origins::new()).unwrap()
        };
        let all = list(&st, &MemoryFilter::default()).unwrap();
        assert_eq!((all.items.len(), all.total), (1, 1));
        let e = list(
            &st,
            &MemoryFilter {
                scope: Some("addon:notes".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
        assert_eq!(e.code, "invalid_input");
        for r in [
            why(&st, &addon.id).map(|_| ()),
            delete(&st, &addon.id).map(|_| ()),
            edit(&st, &addon.id, input("x", "account")).map(|_| ()),
        ] {
            assert_eq!(r.unwrap_err().code, "not_found");
        }
        assert!(add(&st, input("x", "addon:notes")).is_err());
        assert!(add(&st, input("x", "project:nope")).is_err());
        let json = export_json(&st).unwrap().to_string();
        assert!(json.contains("Prefers metric units") && !json.contains("Its own thing"));
        assert!(mem::get(&st.db().unwrap(), &addon.id).unwrap().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn memories_are_added_edited_filtered_and_deleted_with_undo() {
        let (st, dir) = state();
        let a = add(&st, input("Prefers metric units", "account")).unwrap();
        assert!(a.said_by_you && !a.third_party);
        let e = edit(
            &st,
            &a.id,
            input("Prefers metric units and 24-hour time", "account"),
        )
        .unwrap();
        assert_eq!(why(&st, &e.id).unwrap().versions.len(), 1);
        add(&st, input("Likes tea", "account")).unwrap();
        let hit = list(
            &st,
            &MemoryFilter {
                query: Some("metric".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!((hit.items.len(), hit.total), (1, 2));

        let token = delete(&st, &a.id).unwrap().undo;
        assert_eq!(list(&st, &MemoryFilter::default()).unwrap().total, 1);
        assert_eq!(restore(&st, token).unwrap().id, a.id);
        assert!(restore(&st, token).is_err(), "once");
        assert_eq!(list(&st, &MemoryFilter::default()).unwrap().total, 2);

        set_settings(&st, false, false, false).unwrap();
        assert_eq!(
            add(&st, input("x", "account")).unwrap_err().code,
            "memory_off"
        );
        assert!(!overview(&st).unwrap().enabled);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn suggestions_are_kept_or_dismissed_and_dismissing_undoes() {
        let (st, dir) = state();
        let ids: Vec<String> = ["Lives in Lisbon", "Works at Example Ltd"]
            .iter()
            .map(|t| mem::suggest(&st.db().unwrap(), suggestion(t)).unwrap().id)
            .collect();
        assert_eq!(pending(&st).unwrap().len(), 2);
        assert_eq!(list(&st, &MemoryFilter::default()).unwrap().total, 0);
        assert!(keep(&st, &ids[0]).unwrap().kept_by_you);
        let one = dismiss(&st, &ids[1]).unwrap();
        assert!(pending(&st).unwrap().is_empty());
        assert_eq!(undo_dismiss(&st, one.undo).unwrap(), 1);
        let all = dismiss_all(&st).unwrap();
        assert_eq!(all.count, 1);
        assert_eq!(undo_dismiss(&st, all.undo).unwrap(), 1);
        assert_eq!(pending(&st).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn delete_all_takes_the_map_too_and_undo_brings_both_back() {
        let (st, dir) = state();
        add(&st, input("Prefers metric units", "account")).unwrap();
        {
            let db = st.db().unwrap();
            mem::map::add_entity(
                &db,
                Scope::Account,
                mem::map::EntityKind::Person,
                "Dana Ruiz",
            )
            .unwrap();
        }
        let d = delete_all(&st).unwrap();
        assert_eq!(d.count, 1);
        {
            let db = st.db().unwrap();
            assert!(
                mem::map::list_entities(&db, &Default::default())
                    .unwrap()
                    .is_empty()
            );
        }
        assert_eq!(restore_all(&st, d.undo).unwrap().left_out, 0);
        let db = st.db().unwrap();
        assert_eq!(
            mem::map::list_entities(&db, &Default::default())
                .unwrap()
                .len(),
            1
        );
        drop(db);
        assert_eq!(list(&st, &MemoryFilter::default()).unwrap().total, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #346: editing, deleting or deleting every memory leaves no frozen profile copy of
    /// the old text in any chat.
    #[test]
    fn memory_changes_leave_no_frozen_copy_behind() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let rows = |st: &AppState| -> i64 {
            st.db()
                .unwrap()
                .query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
                .unwrap()
        };
        let freeze = |st: &AppState| {
            let db = st.db().unwrap();
            let conv = dn_store::chat::get_conversation(&db, c.id).unwrap();
            let s = crate::settings::load(&db).unwrap();
            crate::chat_profile::for_turn(&db, &conv, &s, dn_core::origin::Locality::OnDevice)
                .unwrap()
        };
        let it = add(&st, input("Prefers metric units", "account")).unwrap();
        assert!(freeze(&st).unwrap().text.contains("metric"));
        assert_eq!(rows(&st), 1);

        edit(&st, &it.id, input("Prefers imperial units", "account")).unwrap();
        assert_eq!(rows(&st), 0, "the edit cleared the old text at once");
        assert!(freeze(&st).unwrap().text.contains("imperial"));

        delete(&st, &it.id).unwrap();
        assert_eq!(rows(&st), 0, "deleted with its frozen copies");

        add(&st, input("Writes in British English", "account")).unwrap();
        freeze(&st).unwrap();
        assert_eq!(rows(&st), 1);
        delete_all(&st).unwrap();
        assert_eq!(rows(&st), 0, "Delete all memories clears every frozen copy");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// ADR-0022: revoking an origin removes the frozen copies of its memories, and the age
    /// sweep sees their origins.
    #[test]
    fn a_revoked_origin_removes_frozen_copies_through_the_runner() {
        let (st, dir) = state();
        let c = st.create_conversation().unwrap();
        let mail = dn_core::origin::OriginId::mcp("gmail").unwrap();
        {
            let db = st.db().unwrap();
            let tag = Origins::one(
                mail.clone(),
                dn_store::retention::stamp(&db, &mail).unwrap(),
            );
            let it = mem::add_user(
                &db,
                Scope::Account,
                Kind::Fact,
                "trip",
                "Flies Friday.",
                None,
            )
            .unwrap();
            db.execute(
                "UPDATE memory_items SET origins = ?2 WHERE id = ?1",
                rusqlite::params![it.id, tag.to_json()],
            )
            .unwrap();
            let conv = dn_store::chat::get_conversation(&db, c.id).unwrap();
            let s = crate::settings::load(&db).unwrap();
            crate::chat_profile::for_turn(&db, &conv, &s, dn_core::origin::Locality::OnDevice)
                .unwrap()
                .unwrap();
        }
        {
            let db = st.db().unwrap();
            let present: Vec<_> = crate::origins::PRESENT
                .iter()
                .flat_map(|p| p(&db).unwrap())
                .collect();
            assert!(present.iter().any(|(o, _)| *o == mail));
        }
        {
            let mut db = st.db().unwrap();
            dn_store::retention::revoke_and_remove(&mut db, &mail, crate::origins::REMOVERS)
                .unwrap();
            let n: i64 = db
                .query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
                .unwrap();
            assert_eq!(
                n, 0,
                "no frozen copy of the revoked origin's memory is left"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
