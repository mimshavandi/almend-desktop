//! The People, Organisations and Projects tabs of Settings › Memory (MemoryMap in the Design
//! System, ADR-0020 §4.3): the lists, one entity's panel, and the link suggestions and merge
//! proposals in Waiting for you.
//!
//! Same rules as [`crate::memory`]: only the account's and the projects' entities, links and
//! aliases; an add-on's are refused by id, never listed. Everything returned is plain text.
//!
//! A commitment link reads from the entity's side: `owes_user` is the entity owing the
//! person, `owed_by_user` is the person owing the entity.

use crate::commands::{AppStateRef, blocking};
use crate::error::{IpcError, IpcResult};
use crate::memory::{
    Held, SourceView, Undoable, allowed, checked_scope, hold, label, page_scopes, scope_exists,
    take,
};
use crate::state::AppState;
use dn_core::Id;
use dn_memory::map::{self, AliasKind, EntityKind, LinkKind};
use dn_memory::{self as mem, Scope, Status, Trust};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The longest search text taken from the page.
const MAX_QUERY: usize = 200;

#[derive(Clone, Debug, Serialize)]
pub struct CommitmentView {
    pub link_id: String,
    /// The person owes the entity (otherwise the entity owes the person).
    pub you_owe: bool,
    pub text: String,
    pub due_at: Option<i64>,
    pub memory_id: Option<String>,
}

/// A person, organisation or project in a list.
#[derive(Clone, Debug, Serialize)]
pub struct EntityRow {
    pub id: String,
    pub kind: EntityKind,
    pub name: String,
    pub scope: String,
    pub scope_label: String,
    /// The person themselves.
    pub is_self: bool,
    /// Where a person works.
    pub works_at: Vec<String>,
    /// The projects a person or organisation is a member of.
    pub projects: Vec<String>,
    /// For an organisation or project: how many people.
    pub people: usize,
    /// For a project: how many organisations.
    pub organisations: usize,
    /// For a project: the threads, chats and files filed under it.
    pub threads: usize,
    /// An organisation's domains.
    pub domains: Vec<String>,
    /// Open commitments with or about it.
    pub commitments: Vec<CommitmentView>,
    /// Suggestions and merge proposals about it, in Waiting for you.
    pub waiting: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct AliasView {
    pub id: String,
    pub kind: AliasKind,
    pub value: String,
    /// `user`, `headers`, or the model that proposed it.
    pub created_by: String,
    pub at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct LinkView {
    pub id: String,
    pub kind: LinkKind,
    pub entity_id: String,
    pub entity_name: String,
    pub other_id: Option<String>,
    pub other_name: Option<String>,
    /// What a project is about: a thread, chat or file, as the source named it.
    pub target: Option<String>,
    pub status: Status,
    /// A claim about its source, from someone else's content.
    pub third_party: bool,
    pub trust: Trust,
    pub created_by: String,
    pub updated_at: i64,
    pub due_at: Option<i64>,
    pub source: Option<SourceView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EntityPanel {
    pub row: EntityRow,
    pub aliases: Vec<AliasView>,
    /// Active and waiting links, at either end.
    pub links: Vec<LinkView>,
    /// How many memories name it as their subject.
    pub memories: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct EntityRef {
    pub id: String,
    pub name: String,
    pub kind: EntityKind,
}

/// "These might be one".
#[derive(Clone, Debug, Serialize)]
pub struct MergeView {
    pub id: String,
    pub into: EntityRef,
    pub from: EntityRef,
    /// `same_name`.
    pub reason: String,
    pub from_aliases: usize,
    pub from_links: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct WaitingMap {
    pub links: Vec<LinkView>,
    pub merges: Vec<MergeView>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct EntityQuery {
    pub kind: Option<EntityKind>,
    pub query: Option<String>,
    /// `account` or `project:<id>`; none means Everywhere (the account and every project).
    pub scope: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct EntityRestored {
    pub left_out: usize,
}

// ---- building views

/// An entity of the account or a project: never an add-on's.
fn own(conn: &Connection, id: &str) -> IpcResult<map::Entity> {
    map::get_entity(conn, id)?
        .filter(|e| !matches!(e.scope, Scope::Addon(_)))
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))
}

fn own_link(conn: &Connection, id: &str) -> IpcResult<map::Link> {
    map::get_link(conn, id)?
        .filter(|l| !matches!(l.scope, Scope::Addon(_)))
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))
}

struct Names<'a> {
    conn: &'a Connection,
    seen: HashMap<String, Option<map::Entity>>,
}

impl<'a> Names<'a> {
    fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            seen: HashMap::new(),
        }
    }

    fn get(&mut self, id: &str) -> IpcResult<Option<&map::Entity>> {
        if !self.seen.contains_key(id) {
            self.seen
                .insert(id.to_owned(), map::get_entity(self.conn, id)?);
        }
        Ok(self.seen.get(id).and_then(Option::as_ref))
    }

    fn name(&mut self, id: &str) -> IpcResult<String> {
        Ok(self.get(id)?.map_or_else(String::new, |e| e.name.clone()))
    }
}

fn link_view(names: &mut Names<'_>, l: &map::Link) -> IpcResult<LinkView> {
    Ok(LinkView {
        id: l.id.clone(),
        kind: l.kind,
        entity_id: l.entity_id.clone(),
        entity_name: names.name(&l.entity_id)?,
        other_id: l.other_id.clone(),
        other_name: match &l.other_id {
            Some(o) => Some(names.name(o)?),
            None => None,
        },
        target: l.target.clone(),
        status: l.status,
        third_party: l.third_party,
        trust: l.trust,
        created_by: l.created_by.clone(),
        updated_at: l.updated_at,
        due_at: l.due_at,
        source: l.sources.first().map(SourceView::from),
    })
}

fn row(
    conn: &Connection,
    names: &mut Names<'_>,
    scopes: &[(Scope, String)],
    e: &map::Entity,
) -> IpcResult<EntityRow> {
    let detail = map::entity(conn, &e.id)?
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))?;
    let mut out = EntityRow {
        id: e.id.clone(),
        kind: e.kind,
        name: e.name.clone(),
        scope: e.scope.to_string(),
        scope_label: label(scopes, &e.scope),
        is_self: e.is_self,
        works_at: vec![],
        projects: vec![],
        people: 0,
        organisations: 0,
        threads: 0,
        domains: detail
            .aliases
            .iter()
            .filter(|a| a.kind == AliasKind::Domain)
            .map(|a| a.value.clone())
            .collect(),
        commitments: vec![],
        waiting: 0,
    };
    for l in &detail.links {
        if l.status == Status::Pending {
            out.waiting += 1;
            continue;
        }
        let mine = l.entity_id == e.id;
        match l.kind {
            LinkKind::WorksAt if mine => {
                if let Some(o) = &l.other_id {
                    out.works_at.push(names.name(o)?);
                }
            }
            LinkKind::WorksAt => out.people += 1,
            LinkKind::MemberOf if mine => {
                if let Some(o) = &l.other_id {
                    out.projects.push(names.name(o)?);
                }
            }
            LinkKind::MemberOf => match names.get(&l.entity_id)?.map(|m| m.kind) {
                Some(EntityKind::Person) => out.people += 1,
                Some(EntityKind::Organisation) => out.organisations += 1,
                _ => {}
            },
            LinkKind::About => out.threads += 1,
            LinkKind::OwesUser | LinkKind::OwedByUser => {
                let text = match &l.item_id {
                    Some(i) => mem::get(conn, i)?.map(|m| m.text),
                    None => None,
                };
                out.commitments.push(CommitmentView {
                    link_id: l.id.clone(),
                    you_owe: l.kind == LinkKind::OwedByUser,
                    text: text.unwrap_or_default(),
                    due_at: l.due_at,
                    memory_id: l.item_id.clone(),
                });
            }
        }
    }
    out.waiting += map::merge_proposals(conn)?
        .iter()
        .filter(|m| m.a == e.id || m.b == e.id)
        .count();
    Ok(out)
}

/// Every scope the page has (with labels), and the ones a request names.
type PageScopes = (Vec<(Scope, String)>, Vec<Scope>);

fn scopes_for(conn: &Connection, wanted: Option<&str>) -> IpcResult<PageScopes> {
    let all = page_scopes(conn)?;
    let wanted = match wanted {
        Some(s) => vec![checked_scope(conn, s)?],
        None => all.iter().map(|(k, _)| k.clone()).collect(),
    };
    Ok((all, wanted))
}

// ---- reading

pub fn list(state: &AppState, q: &EntityQuery) -> IpcResult<Vec<EntityRow>> {
    let db = state.db()?;
    let (all, wanted) = scopes_for(&db, q.scope.as_deref())?;
    let query = q
        .query
        .as_deref()
        .map(|s| s.chars().take(MAX_QUERY).collect::<String>());
    let mut names = Names::new(&db);
    let mut out = Vec::new();
    for scope in wanted {
        for e in map::list_entities(
            &db,
            &map::EntityFilter {
                kind: q.kind,
                scope: Some(scope),
                query: query.clone(),
            },
        )? {
            out.push(row(&db, &mut names, &all, &e)?);
        }
    }
    out.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.id.cmp(&b.id))
    });
    Ok(out)
}

pub fn panel(state: &AppState, id: &str) -> IpcResult<EntityPanel> {
    let db = state.db()?;
    let e = own(&db, id)?;
    panel_of(&db, &e)
}

fn panel_of(db: &Connection, e: &map::Entity) -> IpcResult<EntityPanel> {
    let all = page_scopes(db)?;
    let mut names = Names::new(db);
    let detail = map::entity(db, &e.id)?
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))?;
    let links = detail
        .links
        .iter()
        .map(|l| link_view(&mut names, l))
        .collect::<IpcResult<Vec<_>>>()?;
    Ok(EntityPanel {
        row: row(db, &mut names, &all, e)?,
        aliases: detail
            .aliases
            .iter()
            .map(|a| AliasView {
                id: a.id.clone(),
                kind: a.kind,
                value: a.value.clone(),
                created_by: a.created_by.clone(),
                at: a.created_at,
            })
            .collect(),
        links,
        memories: map::items_about(db, &e.id)?.len(),
    })
}

/// The link suggestions and merge proposals waiting.
pub fn waiting(state: &AppState) -> IpcResult<WaitingMap> {
    let db = state.db()?;
    let mut names = Names::new(&db);
    let mut links = Vec::new();
    for l in map::pending_links(&db)? {
        if !matches!(l.scope, Scope::Addon(_)) {
            links.push(link_view(&mut names, &l)?);
        }
    }
    let mut merges = Vec::new();
    for m in map::merge_proposals(&db)? {
        let (Some(a), Some(b)) = (map::entity(&db, &m.a)?, map::entity(&db, &m.b)?) else {
            continue;
        };
        if [&a.entity, &b.entity]
            .iter()
            .any(|e| matches!(e.scope, Scope::Addon(_)))
        {
            continue;
        }
        // The one with more behind it stays; the other goes into it.
        let weight = |d: &map::EntityDetail| d.aliases.len() + d.links.len();
        let (into, from) = if weight(&b) > weight(&a) {
            (b, a)
        } else {
            (a, b)
        };
        let r = |d: &map::EntityDetail| EntityRef {
            id: d.entity.id.clone(),
            name: d.entity.name.clone(),
            kind: d.entity.kind,
        };
        merges.push(MergeView {
            id: m.id,
            into: r(&into),
            from: r(&from),
            reason: m.reason,
            from_aliases: from.aliases.len(),
            from_links: from.links.len(),
        });
    }
    Ok(WaitingMap { links, merges })
}

// ---- changing

pub fn add_entity(
    state: &AppState,
    kind: EntityKind,
    name: &str,
    scope: &str,
) -> IpcResult<EntityRow> {
    let db = state.db()?;
    let scope = checked_scope(&db, scope)?;
    let e = map::add_entity(&db, scope, kind, name)?;
    let all = page_scopes(&db)?;
    row(&db, &mut Names::new(&db), &all, &e)
}

pub fn add_alias(
    state: &AppState,
    entity_id: &str,
    kind: AliasKind,
    value: &str,
) -> IpcResult<EntityPanel> {
    let db = state.db()?;
    let e = own(&db, entity_id)?;
    map::add_alias(&db, &e.id, kind, value)?;
    panel_of(&db, &e)
}

pub fn remove_alias(state: &AppState, entity_id: &str, alias_id: &str) -> IpcResult<EntityPanel> {
    let db = state.db()?;
    let e = own(&db, entity_id)?;
    // The alias must be this entity's: an id from elsewhere is refused.
    let detail = map::entity(&db, &e.id)?
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))?;
    if !detail.aliases.iter().any(|a| a.id == alias_id) {
        return Err(IpcError::new("not_found", "That doesn't exist any more."));
    }
    map::remove_alias(&db, alias_id)?;
    panel_of(&db, &e)
}

pub fn remove_link(state: &AppState, id: &str) -> IpcResult<()> {
    let db = state.db()?;
    own_link(&db, id)?;
    map::remove_link(&db, id)?;
    Ok(())
}

pub fn keep_link(state: &AppState, id: &str) -> IpcResult<()> {
    let db = state.db()?;
    own_link(&db, id)?;
    map::keep_link(&db, id)?;
    Ok(())
}

pub fn dismiss_link(state: &AppState, id: &str) -> IpcResult<()> {
    let db = state.db()?;
    own_link(&db, id)?;
    map::dismiss_link(&db, id)?;
    Ok(())
}

/// A proposal the page may answer: both its entities are the account's or a project's.
fn own_proposal(conn: &Connection, id: &str) -> IpcResult<map::MergeProposal> {
    let m = map::merge_proposals(conn)?
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| IpcError::new("not_found", "That doesn't exist any more."))?;
    own(conn, &m.a)?;
    own(conn, &m.b)?;
    Ok(m)
}

pub fn keep_separate(state: &AppState, id: &str) -> IpcResult<()> {
    let db = state.db()?;
    own_proposal(&db, id)?;
    map::keep_separate(&db, id)?;
    Ok(())
}

pub fn dismiss_merge(state: &AppState, id: &str) -> IpcResult<()> {
    let db = state.db()?;
    own_proposal(&db, id)?;
    map::dismiss_merge(&db, id)?;
    Ok(())
}

pub fn merge(state: &AppState, from: &str, into: &str) -> IpcResult<Undoable> {
    let db = state.db()?;
    // Merging touches who the person is: their own entry is never a side of it, so an
    // address from received mail can't be merged into "you".
    for e in [own(&db, from)?, own(&db, into)?] {
        if e.is_self {
            return Err(IpcError::invalid("This is you. It can't be merged."));
        }
    }
    let m = map::merge(&db, from, into)?;
    let count = m.moved_aliases.len() + m.moved_links.len();
    Ok(Undoable {
        undo: hold(Held::Merge(Box::new(m))),
        count,
    })
}

pub fn undo_merge(state: &AppState, undo: Id) -> IpcResult<EntityRestored> {
    let Held::Merge(m) = take(undo)? else {
        return Err(IpcError::new("expired", "That can no longer be undone."));
    };
    let settings = state.settings()?;
    let db = state.db()?;
    let r = map::unmerge(&db, &m, allowed(&db, &settings), |s| scope_exists(&db, s))?;
    Ok(restored(&r))
}

pub fn delete_entity(state: &AppState, id: &str) -> IpcResult<Undoable> {
    let db = state.db()?;
    let e = own(&db, id)?;
    if e.is_self {
        return Err(IpcError::invalid("This is you. It can't be deleted."));
    }
    let d = map::delete_entity(&db, id)?;
    let count = d.detail.links.len();
    Ok(Undoable {
        undo: hold(Held::Entity(Box::new(d))),
        count,
    })
}

pub fn restore_entity(state: &AppState, undo: Id) -> IpcResult<EntityRestored> {
    let Held::Entity(d) = take(undo)? else {
        return Err(IpcError::new("expired", "That can no longer be undone."));
    };
    let settings = state.settings()?;
    let db = state.db()?;
    let r = map::restore_entity(&db, &d, allowed(&db, &settings), |s| scope_exists(&db, s))?;
    Ok(restored(&r))
}

fn restored(r: &map::Restored) -> EntityRestored {
    EntityRestored {
        left_out: r.left_out_entities.len() + r.left_out_aliases.len() + r.left_out_links.len(),
    }
}

// ---- commands

#[tauri::command]
pub async fn list_memory_entities(
    state: AppStateRef<'_>,
    query: EntityQuery,
) -> IpcResult<Vec<EntityRow>> {
    blocking(&state, move |s| list(s, &query)).await
}

#[tauri::command]
pub async fn memory_entity(state: AppStateRef<'_>, id: String) -> IpcResult<EntityPanel> {
    blocking(&state, move |s| panel(s, &id)).await
}

#[tauri::command]
pub async fn list_waiting_map(state: AppStateRef<'_>) -> IpcResult<WaitingMap> {
    blocking(&state, |s| waiting(s)).await
}

#[tauri::command]
pub async fn add_memory_entity(
    state: AppStateRef<'_>,
    kind: EntityKind,
    name: String,
    scope: String,
) -> IpcResult<EntityRow> {
    blocking(&state, move |s| add_entity(s, kind, &name, &scope)).await
}

#[tauri::command]
pub async fn add_memory_alias(
    state: AppStateRef<'_>,
    entity_id: String,
    kind: AliasKind,
    value: String,
) -> IpcResult<EntityPanel> {
    blocking(&state, move |s| add_alias(s, &entity_id, kind, &value)).await
}

#[tauri::command]
pub async fn remove_memory_alias(
    state: AppStateRef<'_>,
    entity_id: String,
    alias_id: String,
) -> IpcResult<EntityPanel> {
    blocking(&state, move |s| remove_alias(s, &entity_id, &alias_id)).await
}

#[tauri::command]
pub async fn remove_memory_link(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    blocking(&state, move |s| remove_link(s, &id)).await
}

#[tauri::command]
pub async fn keep_memory_link(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    blocking(&state, move |s| keep_link(s, &id)).await
}

#[tauri::command]
pub async fn dismiss_memory_link(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    blocking(&state, move |s| dismiss_link(s, &id)).await
}

#[tauri::command]
pub async fn keep_entities_separate(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    blocking(&state, move |s| keep_separate(s, &id)).await
}

#[tauri::command]
pub async fn dismiss_memory_merge(state: AppStateRef<'_>, id: String) -> IpcResult<()> {
    blocking(&state, move |s| dismiss_merge(s, &id)).await
}

#[tauri::command]
pub async fn merge_memory_entities(
    state: AppStateRef<'_>,
    from: String,
    into: String,
) -> IpcResult<Undoable> {
    blocking(&state, move |s| merge(s, &from, &into)).await
}

#[tauri::command]
pub async fn undo_memory_merge(state: AppStateRef<'_>, undo: Id) -> IpcResult<EntityRestored> {
    blocking(&state, move |s| undo_merge(s, undo)).await
}

#[tauri::command]
pub async fn delete_memory_entity(state: AppStateRef<'_>, id: String) -> IpcResult<Undoable> {
    blocking(&state, move |s| delete_entity(s, &id)).await
}

#[tauri::command]
pub async fn restore_memory_entity(state: AppStateRef<'_>, undo: Id) -> IpcResult<EntityRestored> {
    blocking(&state, move |s| restore_entity(s, undo)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::origin::Origins;
    use dn_memory::map::{NewLink, Observation, Party};
    use dn_memory::{Kind, Source, SourceKind};

    fn state() -> (std::sync::Arc<AppState>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-memory-map-{}", Id::new()));
        let st = AppState::open_for_tests_with_agent(&dir.join("db.sqlite3")).unwrap();
        (st, dir)
    }

    fn mail(db: &Connection, address: &str, name: &str, domain: &str) {
        map::observe(
            db,
            &Observation {
                scope: Scope::Account,
                source: Source {
                    kind: SourceKind::Message,
                    ref_id: format!("m-{address}"),
                    conversation_id: None,
                    title: "A mail".into(),
                    at: 1,
                    quote: None,
                },
                authenticated: true,
                sent_by_user: false,
                from: Party {
                    address: address.into(),
                    display_name: Some(name.into()),
                    registrable_domain: Some(domain.into()),
                },
                to: vec![],
                origins: Origins::new(),
            },
        )
        .unwrap();
    }

    fn people(st: &AppState) -> Vec<EntityRow> {
        list(
            st,
            &EntityQuery {
                kind: Some(EntityKind::Person),
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn people_and_organisations_list_with_what_they_link_to_and_a_panel_with_sources() {
        let (st, dir) = state();
        {
            let db = st.db().unwrap();
            mail(&db, "dana@example.org", "Dana Ruiz", "example.org");
        }
        let people = people(&st);
        assert_eq!(people.len(), 1);
        assert_eq!(people[0].works_at.len(), 1);
        let orgs = list(
            &st,
            &EntityQuery {
                kind: Some(EntityKind::Organisation),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            (orgs.len(), orgs[0].people, orgs[0].domains.clone()),
            (1, 1, vec!["example.org".to_owned()])
        );
        let p = panel(&st, &people[0].id).unwrap();
        assert!(
            p.aliases
                .iter()
                .any(|a| a.value == "dana@example.org" && a.created_by == "headers")
        );
        assert!(
            p.links
                .iter()
                .any(|l| l.kind == LinkKind::WorksAt && l.other_id.is_some())
        );

        let p = add_alias(&st, &people[0].id, AliasKind::Name, "Dana").unwrap();
        let alias = p
            .aliases
            .iter()
            .find(|a| a.value == "Dana")
            .unwrap()
            .id
            .clone();
        assert_eq!(
            remove_alias(&st, &people[0].id, &alias)
                .unwrap()
                .aliases
                .len(),
            p.aliases.len() - 1
        );
        assert!(
            remove_alias(&st, &people[0].id, &alias).is_err(),
            "not this entity's any more"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_addons_entities_links_and_aliases_are_refused_and_never_listed() {
        let (st, dir) = state();
        let (addon, mine) = {
            let db = st.db().unwrap();
            let a = map::add_entity(
                &db,
                Scope::Addon("notes".into()),
                EntityKind::Person,
                "Secret Person",
            )
            .unwrap();
            let m = map::add_entity(&db, Scope::Account, EntityKind::Person, "Dana").unwrap();
            (a, m)
        };
        assert!(people(&st).iter().all(|p| p.name != "Secret Person"));
        assert_eq!(panel(&st, &addon.id).unwrap_err().code, "not_found");
        assert!(add_alias(&st, &addon.id, AliasKind::Name, "x").is_err());
        assert!(delete_entity(&st, &addon.id).is_err());
        assert!(merge(&st, &addon.id, &mine.id).is_err());
        assert!(merge(&st, &mine.id, &addon.id).is_err());
        // The person's own entry is neither merged away nor merged into.
        let me = {
            let db = st.db().unwrap();
            map::set_self(&db, Scope::Account, "Me", &["me@example.org"]).unwrap()
        };
        assert!(merge(&st, &mine.id, &me.id).is_err());
        assert!(merge(&st, &me.id, &mine.id).is_err());
        assert!(delete_entity(&st, &me.id).is_err());
        assert!(people(&st).iter().any(|p| p.id == me.id && p.is_self));
        assert!(add_entity(&st, EntityKind::Person, "x", "addon:notes").is_err());
        assert!(
            list(
                &st,
                &EntityQuery {
                    scope: Some("addon:notes".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
        // An alias of an add-on's entity can't be removed through an entity of the page's.
        let alias = {
            let db = st.db().unwrap();
            map::add_alias(&db, &addon.id, AliasKind::Name, "Sec")
                .unwrap()
                .id
        };
        assert!(remove_alias(&st, &mine.id, &alias).is_err());
        assert!(map::entity(&st.db().unwrap(), &addon.id).unwrap().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn deleting_keeps_the_memories_and_undo_brings_the_person_back_and_merging_undoes() {
        let (st, dir) = state();
        let (dana, d2) = {
            let db = st.db().unwrap();
            let dana =
                map::add_entity(&db, Scope::Account, EntityKind::Person, "Dana Ruiz").unwrap();
            let d2 = map::add_entity(&db, Scope::Account, EntityKind::Person, "Dana").unwrap();
            let it = mem::add_user(
                &db,
                Scope::Account,
                Kind::Fact,
                "Dana Ruiz",
                "Likes tea",
                None,
            )
            .unwrap();
            map::set_subject_entity(&db, &it.id, Some(&dana.id)).unwrap();
            map::link(
                &db,
                NewLink {
                    kind: LinkKind::OwesUser,
                    entity_id: dana.id.clone(),
                    other_id: None,
                    target: None,
                    item_id: Some(it.id),
                    due_at: Some(5),
                    source: None,
                },
            )
            .unwrap();
            (dana, d2)
        };
        let p = panel(&st, &dana.id).unwrap();
        assert_eq!((p.memories, p.row.commitments.len()), (1, 1));
        assert!(!p.row.commitments[0].you_owe);

        let m = merge(&st, &d2.id, &dana.id).unwrap();
        assert!(people(&st).iter().all(|p| p.id != d2.id));
        assert_eq!(undo_merge(&st, m.undo).unwrap().left_out, 0);
        assert!(people(&st).iter().any(|p| p.id == d2.id));

        let d = delete_entity(&st, &dana.id).unwrap();
        assert!(people(&st).iter().all(|p| p.id != dana.id));
        assert_eq!(
            mem::list(&st.db().unwrap(), &Default::default())
                .unwrap()
                .len(),
            1,
            "the memory about her stays"
        );
        assert_eq!(restore_entity(&st, d.undo).unwrap().left_out, 0);
        assert!(restore_entity(&st, d.undo).is_err(), "once");
        assert!(people(&st).iter().any(|p| p.id == dana.id));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_alias_another_entry_holds_is_refused_and_a_domain_fits_only_an_organisation() {
        let (st, dir) = state();
        let (a, b, org) = {
            let db = st.db().unwrap();
            let a = map::add_entity(&db, Scope::Account, EntityKind::Person, "Dana").unwrap();
            let b = map::add_entity(&db, Scope::Account, EntityKind::Person, "Dana Ruiz").unwrap();
            let org = map::add_entity(&db, Scope::Account, EntityKind::Organisation, "Example Ltd")
                .unwrap();
            (a, b, org)
        };
        add_alias(&st, &a.id, AliasKind::Email, "d.ruiz@example.org").unwrap();
        let e = add_alias(&st, &b.id, AliasKind::Email, "d.ruiz@example.org").unwrap_err();
        assert_eq!(e.code, "alias_taken");
        assert_eq!(e.message, "d.ruiz@example.org already belongs to Dana");
        assert!(add_alias(&st, &a.id, AliasKind::Domain, "example.org").is_err());
        add_alias(&st, &org.id, AliasKind::Domain, "example.org").unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_same_name_proposal_waits_until_the_person_merges_or_keeps_them_apart() {
        let (st, dir) = state();
        {
            let db = st.db().unwrap();
            mail(&db, "dana@example.org", "Dana Ruiz", "example.org");
            mail(&db, "d.ruiz@other.example.com", "Dana Ruiz", "example.com");
        }
        let w = waiting(&st).unwrap();
        assert_eq!(w.merges.len(), 1, "{:?}", w.merges);
        assert_eq!(w.merges[0].reason, "same_name");
        assert_eq!(
            people(&st).iter().filter(|p| p.waiting > 0).count(),
            2,
            "each shows 1 waiting"
        );
        keep_separate(&st, &w.merges[0].id).unwrap();
        assert!(waiting(&st).unwrap().merges.is_empty());
        assert_eq!(people(&st).len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
