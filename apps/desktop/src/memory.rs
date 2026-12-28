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
use std::collections::HashMap;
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

/// The messages the source check reads (ADR-0046 §4.2), as the chat shows them now. Each chat's
/// shown branch is read once and kept, so checking many memories in one go (a profile build)
/// reads each chat once.
pub(crate) struct Messages<'a> {
    conn: &'a rusqlite::Connection,
    shown: HashMap<Id, std::collections::HashSet<Id>>,
}

impl<'a> Messages<'a> {
    pub(crate) fn new(conn: &'a rusqlite::Connection) -> Self {
        Self {
            conn,
            shown: HashMap::new(),
        }
    }

    /// A message's text: `None` when it isn't shown any more (removed, a version an edit or
    /// Retry hid, or the id isn't a stored message's), empty when it was redacted (ADR-0022).
    pub(crate) fn now(&mut self, ref_id: &str) -> Result<Option<String>, dn_store::StoreError> {
        let Ok(id) = serde_json::from_value::<Id>(serde_json::Value::String(ref_id.into())) else {
            return Ok(None);
        };
        let m = match dn_store::chat::get_message(self.conn, id) {
            Ok(m) => m,
            Err(dn_store::StoreError::NotFound(_)) => return Ok(None),
            Err(e) => return Err(e),
        };
        let shown = match self.shown.entry(m.conversation_id) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => e.insert(
                dn_store::chat::list_messages(self.conn, m.conversation_id)?
                    .into_iter()
                    .map(|m| m.id)
                    .collect(),
            ),
        };
        if !shown.contains(&id) {
            return Ok(None);
        }
        Ok(Some(if m.redacted { String::new() } else { m.text() }))
    }

    /// The source check of one memory, by its sources.
    pub(crate) fn check(
        &mut self,
        sources: &[Source],
    ) -> Result<mem::SourceCheck, dn_store::StoreError> {
        mem::check_sources(sources, |r| self.now(r))
    }
}

fn source_view(conn: &rusqlite::Connection, s: &Source) -> IpcResult<SourceView> {
    let message = s.kind == SourceKind::Message;
    let gone = message && Messages::new(conn).now(&s.ref_id)?.is_none();
    Ok(SourceView {
        kind: s.kind,
        title: s.title.clone(),
        at: s.at,
        conversation_id: s.conversation_id.clone(),
        message_id: message.then(|| s.ref_id.clone()),
        quote: s.quote.as_ref().map(|q| QuoteView {
            text: q.text.clone(),
            start: q.start,
            end: q.end,
        }),
        gone,
    })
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
    conn: &rusqlite::Connection,
    scopes: &[(Scope, String)],
    it: &mem::Item,
) -> IpcResult<MemoryView> {
    let sources = mem::detail(conn, &it.id)?
        .map(|d| d.sources)
        .unwrap_or_default();
    let first = sources
        .iter()
        .find(|s| s.kind == SourceKind::Message)
        .or_else(|| sources.iter().find(|s| !edit_source(s) && !kept_source(s)));
    let source = first.map(|s| source_view(conn, s)).transpose()?;
    let edited_at = it
        .edited_at
        .or_else(|| sources.iter().find(|s| edit_source(s)).map(|s| s.at));
    let kept_at = sources.iter().find(|s| kept_source(s)).map(|s| s.at);
    let source_check = Messages::new(conn).check(&sources)?;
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
    let items = listed(&db, f, &wanted)?
        .iter()
        .map(|it| view(&db, &all, it))
        .collect::<IpcResult<Vec<_>>>()?;
    Ok(MemoryList { items, total })
}

/// The suggestions waiting, newest first.
pub fn pending(state: &AppState) -> IpcResult<Vec<MemoryView>> {
    let db = state.db()?;
    let all = page_scopes(&db)?;
    mem::pending(&db)?
        .iter()
        .filter(|d| page_item(&d.item))
        .map(|d| view(&db, &all, &d.item))
        .collect()
}

pub fn why(state: &AppState, id: &str) -> IpcResult<WhyView> {
    let db = state.db()?;
    let all = page_scopes(&db)?;
    let d = mem::detail(&db, id)?
        .filter(|d| page_item(&d.item))
        .ok_or_else(|| IpcError::new("not_found", "That memory doesn't exist any more."))?;
    Ok(WhyView {
        memory: view(&db, &all, &d.item)?,
        // An edit or a keep is shown as a tag, not as a source.
        sources: d
            .sources
            .iter()
            .filter(|s| !edit_source(s) && !kept_source(s))
            .map(|s| source_view(&db, s))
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
    view(&db, &page_scopes(&db)?, &it)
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
    view(&db, &page_scopes(&db)?, &it)
}

pub fn keep(state: &AppState, id: &str) -> IpcResult<MemoryView> {
    let db = state.db()?;
    own(&db, id)?;
    let it = mem::keep(&db, id)?;
    view(&db, &page_scopes(&db)?, &it)
}

/// Keep a memory whose source changed or went: it's used in chats again (ADR-0046 §4.2).
pub fn keep_source(state: &AppState, id: &str) -> IpcResult<MemoryView> {
    let db = state.db()?;
    own(&db, id)?;
    let mut messages = Messages::new(&db);
    let it = mem::keep_source(&db, id, |r| messages.now(r))?;
    view(&db, &page_scopes(&db)?, &it)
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
    // With every chat's frozen copy of it (#346).
    let d = crate::chat_profile::delete_memory(&db, id)
        .map_err(|e| IpcError::new("memory", format!("Couldn't delete the memory: {e}")))?;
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
    mem::restore(&db, &d, allowed(&db, &settings))?;
    view(&db, &page_scopes(&db)?, &d.detail.item)
}

pub fn delete_all(state: &AppState) -> IpcResult<Undoable> {
    let db = state.db()?;
    let all = mem::delete_all_memories(&db)?;
    // And every chat's frozen copy (#346).
    crate::chat_profile::delete_all(&db)
        .map_err(|e| IpcError::new("memory", format!("Couldn't clear the chats' memory: {e}")))?;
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
    let r = mem::restore_all(&db, &all, allowed(&db, &settings), |s| scope_exists(&db, s))?;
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
    let scopes: Vec<Scope> = page_scopes(&db)?.into_iter().map(|(k, _)| k).collect();
    let mut items = Vec::new();
    for status in [Status::Active, Status::Pending, Status::Superseded] {
        for scope in &scopes {
            for it in mem::list(
                &db,
                &mem::Filter {
                    status: Some(status),
                    scope: Some(scope.clone()),
                    ..Default::default()
                },
            )? {
                items.extend(mem::detail(&db, &it.id)?);
            }
        }
    }
    items.sort_by(|a, b| (a.item.created_at, &a.item.id).cmp(&(b.item.created_at, &b.item.id)));
    let mut entities = Vec::new();
    for scope in &scopes {
        for e in mem::map::list_entities(
            &db,
            &mem::map::EntityFilter {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )? {
            entities.extend(mem::map::entity(&db, &e.id)?);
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
