//! The Artifacts library page's list: every artifact of every chat, filtered, sorted
//! and paged here, so a filter covers the whole set and not only the pages already loaded.
//!
//! `dn-artifacts` returns its rows; the chat's title and project come from the chat store here
//! (a crate doesn't read another's tables). Artifacts of a deleted chat or of an incognito
//! chat are never listed. A row carries no contents: only a short plain-text excerpt of a text
//! type, so no markup or code reaches a card.

use crate::error::{IpcError, IpcResult};
use dn_artifacts::{ArtifactStore, LibraryEntry};
use dn_core::Id;
use dn_core::artifact::ArtifactType;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Rows in a page when the caller names no limit, and the most it may ask for.
pub const DEFAULT_LIMIT: usize = 50;
pub const MAX_LIMIT: usize = 100;
/// The longest title search accepted (characters).
const MAX_SEARCH_CHARS: usize = 100;
/// The type kinds a filter may name.
const KINDS: [&str; 9] = [
    "html", "react", "svg", "mermaid", "markdown", "code", "doc", "slides", "sheet",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    /// Last changed first.
    #[default]
    Recent,
    /// By title, A to Z.
    Name,
    /// Newest made first.
    Created,
}

/// What the page asks for. Every field may be left out.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct LibraryQuery {
    /// From a page's `next_cursor`; absent for the first page.
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    /// Only these type kinds (`html`, `react`, `svg`, `mermaid`, `markdown`, `code`, `doc`).
    pub kinds: Option<Vec<String>>,
    /// Words in the title, any case.
    pub search: Option<String>,
    /// A project's id, or `"none"` for chats in no project. Absent: all.
    pub project_id: Option<String>,
    pub sort: Option<Sort>,
}

/// A chat as the library needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatInfo {
    pub title: String,
    pub project_id: Option<Id>,
    pub project_name: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LibraryRow {
    pub id: Id,
    pub conversation_id: Id,
    pub chat_title: String,
    pub project_id: Option<Id>,
    pub project_name: Option<String>,
    pub artifact_type: ArtifactType,
    pub title: String,
    pub latest_n: u32,
    /// 0 for a single-file artifact.
    pub file_count: u32,
    pub created_at: String,
    pub updated_at: String,
    /// Plain text for markdown, code and diagrams; none for the rest.
    pub excerpt: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LibraryPage {
    pub items: Vec<LibraryRow>,
    pub next_cursor: Option<String>,
    /// How many match the filters.
    pub total: usize,
    /// How many there are with no filter (the project filter included).
    pub total_unfiltered: usize,
}

fn kind_of(t: &ArtifactType) -> &'static str {
    match t {
        ArtifactType::Html => "html",
        ArtifactType::React => "react",
        ArtifactType::Svg => "svg",
        ArtifactType::Mermaid => "mermaid",
        ArtifactType::Markdown => "markdown",
        ArtifactType::Code { .. } => "code",
        ArtifactType::Doc => "doc",
        ArtifactType::Slides => "slides",
        ArtifactType::Sheet => "sheet",
    }
}

/// Rows of `entries` whose chat is in `chats`, filtered, sorted and cut to a page. No excerpts
/// yet: they cost a read each, so only the page's get one.
pub fn select(
    entries: Vec<LibraryEntry>,
    chats: &HashMap<Id, ChatInfo>,
    q: &LibraryQuery,
) -> IpcResult<(Vec<LibraryRow>, Option<String>, usize, usize)> {
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(IpcError::invalid(format!(
            "A page holds 1 to {MAX_LIMIT} artifacts."
        )));
    }
    let offset = match &q.cursor {
        None => 0,
        Some(c) => c
            .parse::<usize>()
            .map_err(|_| IpcError::invalid("That page isn't valid any more."))?,
    };
    if let Some(kinds) = &q.kinds
        && let Some(bad) = kinds.iter().find(|k| !KINDS.contains(&k.as_str()))
    {
        return Err(IpcError::invalid(format!(
            "`{bad}` isn't a kind of artifact."
        )));
    }
    let search = q
        .search
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);
    if search
        .as_ref()
        .is_some_and(|s| s.chars().count() > MAX_SEARCH_CHARS)
    {
        return Err(IpcError::invalid("That search is too long."));
    }
    enum Proj {
        All,
        None,
        One(Id),
    }
    let project = match q.project_id.as_deref() {
        None => Proj::All,
        Some("none") => Proj::None,
        Some(id) => Proj::One(
            serde_json::from_value::<Id>(serde_json::Value::String(id.into()))
                .map_err(|_| IpcError::invalid("That project isn't valid."))?,
        ),
    };

    let mut rows: Vec<(LibraryEntry, &ChatInfo)> = entries
        .into_iter()
        .filter_map(|e| chats.get(&e.summary.conversation_id).map(|c| (e, c)))
        .filter(|(_, c)| match &project {
            Proj::All => true,
            Proj::None => c.project_id.is_none(),
            Proj::One(id) => c.project_id == Some(*id),
        })
        .collect();
    let total_unfiltered = rows.len();
    rows.retain(|(e, _)| {
        q.kinds
            .as_ref()
            .is_none_or(|k| k.iter().any(|k| k == kind_of(&e.summary.artifact_type)))
            && search
                .as_ref()
                .is_none_or(|s| e.summary.title.to_lowercase().contains(s.as_str()))
    });
    let total = rows.len();
    match q.sort.unwrap_or_default() {
        // dn-artifacts hands them over newest change first; keep that order.
        Sort::Recent => {}
        Sort::Created => rows.sort_by(|a, b| {
            b.0.summary
                .created_at
                .cmp(&a.0.summary.created_at)
                .then(b.0.summary.id.to_string().cmp(&a.0.summary.id.to_string()))
        }),
        Sort::Name => rows.sort_by(|a, b| {
            a.0.summary
                .title
                .to_lowercase()
                .cmp(&b.0.summary.title.to_lowercase())
                .then(a.0.summary.id.to_string().cmp(&b.0.summary.id.to_string()))
        }),
    }
    let next = (offset + limit < total).then(|| (offset + limit).to_string());
    let items = rows
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(e, c)| LibraryRow {
            id: e.summary.id,
            conversation_id: e.summary.conversation_id,
            chat_title: c.title.clone(),
            project_id: c.project_id,
            project_name: c.project_name.clone(),
            artifact_type: e.summary.artifact_type,
            title: e.summary.title,
            latest_n: e.summary.latest_n,
            file_count: e.file_count,
            created_at: e.summary.created_at,
            updated_at: e.summary.updated_at,
            excerpt: None,
        })
        .collect();
    Ok((items, next, total, total_unfiltered))
}

/// The chats whose artifacts the library may show: not deleted, not incognito.
pub fn visible_chats(conn: &rusqlite::Connection) -> IpcResult<HashMap<Id, ChatInfo>> {
    let projects: HashMap<Id, String> = dn_store::project::list_projects(conn)?
        .into_iter()
        .map(|p| (p.project.id, p.project.name))
        .collect();
    Ok(dn_store::chat::list_conversations(conn)?
        .into_iter()
        .filter(|c| !c.incognito)
        .map(|c| {
            let project_name = c.project_id.and_then(|p| projects.get(&p).cloned());
            (
                c.id,
                ChatInfo {
                    title: c.title,
                    project_id: c.project_id,
                    project_name,
                },
            )
        })
        .collect())
}

/// One page of the library.
pub fn page(conn: &rusqlite::Connection, q: &LibraryQuery) -> IpcResult<LibraryPage> {
    let chats = visible_chats(conn)?;
    let store = ArtifactStore::new(conn);
    let entries = store.list_all().map_err(crate::artifacts::store_error)?;
    let (mut items, next_cursor, total, total_unfiltered) = select(entries, &chats, q)?;
    let ids: Vec<Id> = items.iter().map(|r| r.id).collect();
    let mut excerpts = store
        .excerpts(&ids)
        .map_err(crate::artifacts::store_error)?;
    for r in &mut items {
        r.excerpt = excerpts.remove(&r.id);
    }
    Ok(LibraryPage {
        items,
        next_cursor,
        total,
        total_unfiltered,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_artifacts::ArtifactSummary;

    fn entry(
        conv: Id,
        ty: ArtifactType,
        title: &str,
        created: &str,
        updated: &str,
    ) -> LibraryEntry {
        LibraryEntry {
            summary: ArtifactSummary {
                id: Id::new(),
                conversation_id: conv,
                artifact_type: ty,
                title: title.into(),
                latest_n: 1,
                created_at: created.into(),
                updated_at: updated.into(),
            },
            file_count: 0,
        }
    }

    fn fixture() -> (Vec<LibraryEntry>, HashMap<Id, ChatInfo>, Id, Id, Id) {
        let (inbox, proj, hidden) = (Id::new(), Id::new(), Id::new());
        let p = Id::new();
        let mut chats = HashMap::new();
        chats.insert(
            inbox,
            ChatInfo {
                title: "Loose chat".into(),
                project_id: None,
                project_name: None,
            },
        );
        chats.insert(
            proj,
            ChatInfo {
                title: "Plan".into(),
                project_id: Some(p),
                project_name: Some("Q1".into()),
            },
        );
        // `hidden` (deleted or incognito) is not in `chats`.
        let entries = vec![
            entry(
                inbox,
                ArtifactType::Markdown,
                "banana notes",
                "2026-01-03",
                "2026-03-01",
            ),
            entry(
                proj,
                ArtifactType::Html,
                "Apple page",
                "2026-01-02",
                "2026-02-01",
            ),
            entry(
                inbox,
                ArtifactType::Svg,
                "cherry",
                "2026-01-01",
                "2026-01-15",
            ),
            entry(
                hidden,
                ArtifactType::Markdown,
                "secret",
                "2026-01-04",
                "2026-04-01",
            ),
        ];
        (entries, chats, inbox, proj, p)
    }

    fn titles(q: &LibraryQuery) -> Vec<String> {
        let (e, c, ..) = fixture();
        select(e, &c, q)
            .unwrap()
            .0
            .into_iter()
            .map(|r| r.title)
            .collect()
    }

    #[test]
    fn chats_that_are_hidden_are_not_listed_and_do_not_count() {
        let (e, c, ..) = fixture();
        let (rows, next, total, unfiltered) = select(e, &c, &LibraryQuery::default()).unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|r| r.title != "secret"));
        assert_eq!((next, total, unfiltered), (None, 3, 3));
        assert_eq!(rows[0].chat_title, "Loose chat");
        assert_eq!(rows[1].project_name.as_deref(), Some("Q1"));
    }

    #[test]
    fn sorts_recent_name_and_created() {
        let q = |s| LibraryQuery {
            sort: Some(s),
            ..Default::default()
        };
        assert_eq!(
            titles(&q(Sort::Recent)),
            ["banana notes", "Apple page", "cherry"]
        );
        assert_eq!(
            titles(&q(Sort::Name)),
            ["Apple page", "banana notes", "cherry"]
        );
        assert_eq!(
            titles(&q(Sort::Created)),
            ["banana notes", "Apple page", "cherry"]
        );
    }

    #[test]
    fn filters_by_kind_search_and_project_and_totals_follow() {
        let (e, c, _, _, p) = fixture();
        let q = LibraryQuery {
            kinds: Some(vec!["markdown".into(), "svg".into()]),
            ..Default::default()
        };
        let (rows, _, total, unfiltered) = select(e.clone(), &c, &q).unwrap();
        assert_eq!((rows.len(), total, unfiltered), (2, 2, 3));
        let q = LibraryQuery {
            search: Some("  APPLE ".into()),
            ..Default::default()
        };
        assert_eq!(select(e.clone(), &c, &q).unwrap().0[0].title, "Apple page");
        let q = LibraryQuery {
            project_id: Some(p.to_string()),
            ..Default::default()
        };
        let (rows, _, total, unfiltered) = select(e.clone(), &c, &q).unwrap();
        assert_eq!((rows.len(), total, unfiltered), (1, 1, 1));
        let q = LibraryQuery {
            project_id: Some("none".into()),
            ..Default::default()
        };
        assert_eq!(select(e, &c, &q).unwrap().0.len(), 2);
    }

    #[test]
    fn pages_follow_the_cursor_and_end_with_none() {
        let (e, c, ..) = fixture();
        let q = |cursor: Option<&str>| LibraryQuery {
            limit: Some(2),
            cursor: cursor.map(Into::into),
            ..Default::default()
        };
        let (first, next, total, _) = select(e.clone(), &c, &q(None)).unwrap();
        assert_eq!((first.len(), total), (2, 3));
        let next = next.expect("one more page");
        let (second, next, ..) = select(e, &c, &q(Some(&next))).unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(next, None);
    }

    #[test]
    fn bad_input_is_refused_with_words() {
        let (e, c, ..) = fixture();
        for q in [
            LibraryQuery {
                limit: Some(0),
                ..Default::default()
            },
            LibraryQuery {
                limit: Some(MAX_LIMIT + 1),
                ..Default::default()
            },
            LibraryQuery {
                cursor: Some("abc".into()),
                ..Default::default()
            },
            LibraryQuery {
                kinds: Some(vec!["exe".into()]),
                ..Default::default()
            },
            LibraryQuery {
                project_id: Some("not-an-id".into()),
                ..Default::default()
            },
            LibraryQuery {
                search: Some("x".repeat(MAX_SEARCH_CHARS + 1)),
                ..Default::default()
            },
        ] {
            let err = select(e.clone(), &c, &q).unwrap_err();
            assert_eq!(err.code, "invalid_input");
        }
    }

    #[test]
    fn the_page_joins_real_chats_and_leaves_out_deleted_and_incognito_ones() {
        use dn_artifacts::OpContext;
        let conn = dn_store::open_in_memory(&crate::state::migration_sets()).unwrap();
        let project = dn_store::project::create_project(&conn, "Q1").unwrap();
        let plain = dn_store::chat::create_conversation(&conn, "Loose").unwrap();
        let inside =
            dn_store::chat::create_conversation_in(&conn, "Plan", Some(project.id)).unwrap();
        let hidden =
            dn_store::chat::create_conversation_with(&conn, "Private", None, true).unwrap();
        let gone = dn_store::chat::create_conversation(&conn, "Gone").unwrap();
        let store = ArtifactStore::new(&conn);
        let make = |chat: Id, title: &str, ty: ArtifactType, body: &str| {
            store
                .create(chat, &ty, title, body, &[], &[], &OpContext::user())
                .unwrap()
                .artifact_id
        };
        make(
            plain.id,
            "Notes",
            ArtifactType::Markdown,
            "# Notes\n\nfirst words",
        );
        make(
            inside.id,
            "Page",
            ArtifactType::Html,
            "<script>alert(1)</script>",
        );
        make(hidden.id, "Secret", ArtifactType::Markdown, "x");
        make(gone.id, "Old", ArtifactType::Markdown, "x");
        dn_store::chat::delete_conversation(&conn, gone.id).unwrap();

        let page = page(&conn, &LibraryQuery::default()).unwrap();
        assert_eq!((page.total, page.total_unfiltered), (2, 2));
        let titles: Vec<_> = page.items.iter().map(|r| r.title.as_str()).collect();
        assert!(
            titles.contains(&"Notes") && titles.contains(&"Page"),
            "{titles:?}"
        );
        let notes = page.items.iter().find(|r| r.title == "Notes").unwrap();
        assert_eq!(notes.chat_title, "Loose");
        assert_eq!(notes.excerpt.as_deref(), Some("# Notes first words"));
        let html = page.items.iter().find(|r| r.title == "Page").unwrap();
        assert_eq!(html.project_name.as_deref(), Some("Q1"));
        assert_eq!(html.excerpt, None, "no markup reaches a card");
    }
}
