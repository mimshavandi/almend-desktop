//! The Definitions card on a project's page (DataDefinitions in the Design System): list,
//! add, edit, confirm or mark as draft, delete with Undo. Every write here is the person's
//! own action; the model only ever suggests (the suggestion card, through its own commands).
//!
//! The rows are dn-data's ([`dn_data::definitions::store`]); this module adds what the card
//! shows: each definition in plain words, whether it still fits the project's files, and the
//! files' columns for the form.

use crate::commands::{AppStateRef, blocking};
use crate::error::{IpcError, IpcResult};
use crate::state::AppState;
use dn_core::Id;
use dn_data::ColumnType;
use dn_data::definitions::store;
use dn_data::definitions::{
    Body, Definition, FileColumns, Fit, SetBy, Source, Status, Target, store::StoreError,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// How long a deleted definition can be put back (the Undo toast's 10 s, with margin).
const UNDO_WINDOW: Duration = Duration::from_secs(30);

impl From<StoreError> for IpcError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Invalid(i) => IpcError::invalid(i.0),
            StoreError::Duplicate(_) | StoreError::TooMany => IpcError::invalid(e.to_string()),
            StoreError::NotFound => IpcError::new("not_found", e.to_string()),
            StoreError::Sql(_) | StoreError::Corrupt(_) => {
                tracing::warn!("definitions: {e}");
                IpcError::new("storage", "Couldn't read or save the definitions.")
            }
        }
    }
}

/// A column, typed as the fact sheet types it.
#[derive(Clone, Debug, Serialize)]
pub struct ColumnView {
    pub name: String,
    /// `number`, `date`, `yes_no`, `text`, `mixed` or `empty`.
    pub kind: &'static str,
}

/// One of the project's data files, with its columns.
#[derive(Clone, Debug, Serialize)]
pub struct FileView {
    pub file: String,
    pub columns: Vec<ColumnView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceView {
    /// `added`, `correction` or `imported`.
    pub kind: &'static str,
    /// The chat a correction came from, while it exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<Id>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub conversation_title: Option<String>,
    /// The person's words the suggestion quoted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// The file an imported definition came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct VersionView {
    pub name: String,
    pub words: String,
    pub status: Status,
    pub set_at_ms: i64,
}

/// A definition as the card shows it.
#[derive(Clone, Debug, Serialize)]
pub struct DefinitionView {
    pub id: Id,
    /// `term`, `metric` or `join`.
    pub kind: &'static str,
    pub name: String,
    pub synonyms: Vec<String>,
    pub description: Option<String>,
    /// In plain words: "Sum of amount in orders.csv, where status is not refund".
    pub words: String,
    pub status: Status,
    pub set_at_ms: i64,
    pub source: SourceView,
    /// Why it no longer fits its files, if it doesn't.
    pub unusable: Option<String>,
    /// What it holds, for the edit form.
    pub target: Target,
    /// Earlier versions, newest first.
    pub versions: Vec<VersionView>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DefinitionsView {
    pub definitions: Vec<DefinitionView>,
    /// The project's CSV and spreadsheet files, with their columns.
    pub files: Vec<FileView>,
}

/// What the form sends. Who set it, when, and where it came from are the app's to fill in.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DefinitionInput {
    pub name: String,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    pub target: Target,
    pub status: Status,
}

fn kind_text(t: ColumnType) -> &'static str {
    match t {
        ColumnType::Integer | ColumnType::Number => "number",
        ColumnType::Date => "date",
        ColumnType::Boolean => "yes_no",
        ColumnType::Text => "text",
        ColumnType::Mixed => "mixed",
        ColumnType::Empty => "empty",
    }
}

/// The columns of each of the project's data files (a spreadsheet: its first sheet, as the
/// data tools read it). A file that can't be read is left out, and its definitions show as
/// not usable.
pub fn file_columns(state: &AppState, project: Id) -> IpcResult<Vec<FileColumns>> {
    let Some(root) = state.project_files_root() else {
        return Ok(vec![]);
    };
    let files = {
        let db = state.db()?;
        dn_store::project::list_files(&db, project)?
    };
    let mut out = Vec::new();
    for f in files.iter().filter(|f| dn_data::tool::reads(&f.name)) {
        let Ok(bytes) = std::fs::read(dn_store::project::file_path(root, f)) else {
            tracing::warn!("definitions: a file's copy can't be read");
            continue;
        };
        if let Ok(mut tables) = dn_data::read(&f.name, &bytes, &dn_data::Limits::default())
            && !tables.is_empty()
        {
            out.push(FileColumns::of(&f.name, &tables.remove(0)));
        }
    }
    Ok(out)
}

fn source_view(state: &AppState, s: &Source) -> SourceView {
    match s {
        Source::Added => SourceView {
            kind: "added",
            conversation_id: None,
            conversation_title: None,
            quote: None,
            file: None,
        },
        Source::Imported { file, .. } => SourceView {
            kind: "imported",
            conversation_id: None,
            conversation_title: None,
            quote: None,
            file: Some(file.clone()),
        },
        Source::Correction {
            conversation,
            quote,
            ..
        } => {
            let title = state
                .db()
                .ok()
                .and_then(|db| dn_store::chat::get_conversation(&db, *conversation).ok())
                .map(|c| c.title);
            SourceView {
                kind: "correction",
                conversation_id: title.as_ref().map(|_| *conversation),
                conversation_title: title,
                quote: Some(quote.clone()),
                file: None,
            }
        }
    }
}

pub fn view(state: &AppState, d: &Definition, files: &[FileColumns]) -> DefinitionView {
    let b = &d.body;
    DefinitionView {
        id: d.id,
        kind: match b.target.kind() {
            dn_data::definitions::Kind::Term => "term",
            dn_data::definitions::Kind::Metric => "metric",
            dn_data::definitions::Kind::Join => "join",
        },
        name: b.name.clone(),
        synonyms: b.synonyms.clone(),
        description: b.description.clone(),
        words: b.words(),
        status: b.status,
        set_at_ms: b.set_at_ms,
        source: source_view(state, &b.source),
        unusable: match b.fit(files) {
            Fit::Usable => None,
            Fit::Unusable(why) => Some(why),
        },
        target: b.target.clone(),
        versions: d
            .versions
            .iter()
            .map(|v| VersionView {
                name: v.name.clone(),
                words: v.words(),
                status: v.status,
                set_at_ms: v.set_at_ms,
            })
            .collect(),
    }
}

fn check_project(state: &AppState, project: Id) -> IpcResult<()> {
    let db = state.db()?;
    dn_store::project::get_project(&db, project)?;
    Ok(())
}

pub fn list(state: &AppState, project: Id) -> IpcResult<DefinitionsView> {
    check_project(state, project)?;
    let files = file_columns(state, project)?;
    let defs = store::list(&*state.db()?, project)?;
    Ok(DefinitionsView {
        definitions: defs.iter().map(|d| view(state, d, &files)).collect(),
        files: files
            .iter()
            .map(|f| FileView {
                file: f.file.clone(),
                columns: f
                    .columns
                    .iter()
                    .map(|(n, t)| ColumnView {
                        name: n.clone(),
                        kind: kind_text(*t),
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// Saves the person's definition: new, or an edit of `id` (which keeps where it came from,
/// and the old one as an earlier version). It must fit the project's files as they are now.
pub fn save(
    state: &AppState,
    project: Id,
    id: Option<Id>,
    input: DefinitionInput,
) -> IpcResult<DefinitionView> {
    check_project(state, project)?;
    let files = file_columns(state, project)?;
    let source = match id {
        Some(id) => store::get(&*state.db()?, project, id)?.body.source,
        None => Source::Added,
    };
    let body = Body {
        name: input.name,
        synonyms: input.synonyms,
        description: input.description,
        target: input.target,
        status: input.status,
        set_by: SetBy::Person,
        set_at_ms: 0,
        source,
    }
    .cleaned()
    .map_err(|e| IpcError::invalid(e.0))?;
    if let Fit::Unusable(why) = body.fit(&files) {
        return Err(IpcError::invalid(why));
    }
    let now = dn_store::now_ms();
    let def = {
        let mut db = state.db()?;
        match id {
            Some(id) => store::edit(&mut db, project, id, &body, now)?,
            None => store::add(&mut db, project, &body, now)?,
        }
    };
    Ok(view(state, &def, &files))
}

pub fn set_status(
    state: &AppState,
    project: Id,
    id: Id,
    status: Status,
) -> IpcResult<DefinitionView> {
    check_project(state, project)?;
    let def = store::set_status(&mut *state.db()?, project, id, status, dn_store::now_ms())?;
    let files = file_columns(state, project)?;
    Ok(view(state, &def, &files))
}

/// Deleted definitions, held in memory for Undo: never handed to the page, so the page
/// can't write a definition's source or history back.
type Held = HashMap<Id, (Id, Definition, Instant)>;

/// Undo token → (project, the deleted definition, when it was deleted).
static HELD: LazyLock<Mutex<Held>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn held() -> std::sync::MutexGuard<'static, Held> {
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Clone, Debug, Serialize)]
pub struct Deleted {
    /// For [`restore`], within the Undo time.
    pub undo: Id,
}

pub fn delete(state: &AppState, project: Id, id: Id) -> IpcResult<Deleted> {
    check_project(state, project)?;
    let def = store::delete(&mut *state.db()?, project, id)?;
    let token = Id::new();
    let mut h = held();
    h.retain(|_, (_, _, at)| at.elapsed() < UNDO_WINDOW);
    h.insert(token, (project, def, Instant::now()));
    Ok(Deleted { undo: token })
}

pub fn restore(state: &AppState, project: Id, undo: Id) -> IpcResult<DefinitionView> {
    let (p, def, at) = held()
        .remove(&undo)
        .ok_or_else(|| IpcError::new("expired", "The definition can no longer be restored."))?;
    if p != project || at.elapsed() >= UNDO_WINDOW {
        return Err(IpcError::new(
            "expired",
            "The definition can no longer be restored.",
        ));
    }
    store::restore(&mut *state.db()?, project, &def, dn_store::now_ms())?;
    let files = file_columns(state, project)?;
    Ok(view(state, &def, &files))
}

#[tauri::command]
pub async fn list_definitions(
    state: AppStateRef<'_>,
    project_id: Id,
) -> IpcResult<DefinitionsView> {
    blocking(&state, move |s| list(s, project_id)).await
}

#[tauri::command]
pub async fn save_definition(
    state: AppStateRef<'_>,
    project_id: Id,
    id: Option<Id>,
    input: DefinitionInput,
) -> IpcResult<DefinitionView> {
    blocking(&state, move |s| save(s, project_id, id, input)).await
}

#[tauri::command]
pub async fn set_definition_status(
    state: AppStateRef<'_>,
    project_id: Id,
    id: Id,
    status: Status,
) -> IpcResult<DefinitionView> {
    blocking(&state, move |s| set_status(s, project_id, id, status)).await
}

#[tauri::command]
pub async fn delete_definition(
    state: AppStateRef<'_>,
    project_id: Id,
    id: Id,
) -> IpcResult<Deleted> {
    blocking(&state, move |s| delete(s, project_id, id)).await
}

#[tauri::command]
pub async fn restore_definition(
    state: AppStateRef<'_>,
    project_id: Id,
    undo: Id,
) -> IpcResult<DefinitionView> {
    blocking(&state, move |s| restore(s, project_id, undo)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_data::aggregate::{Filter, FilterOp, Op};
    use dn_data::definitions::{ColumnRef, MetricQuery};

    fn state() -> (std::sync::Arc<AppState>, Id, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-defs-{}", Id::new()));
        let st = AppState::open_for_tests_with_agent(&dir.join("db.sqlite3")).unwrap();
        let project = {
            let db = st.db().unwrap();
            dn_store::project::create_project(&db, "Sales").unwrap()
        };
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let p = src.join("orders.csv");
        std::fs::write(
            &p,
            b"order_id,amount,status,customer_name\n1,10.50,paid,Ana\n2,4.00,refund,Ben\n",
        )
        .unwrap();
        crate::projects::add_files(&st, project.id, &[p]).unwrap();
        (st, project.id, dir)
    }

    fn revenue(measure: &str) -> DefinitionInput {
        DefinitionInput {
            name: "Revenue".into(),
            synonyms: vec!["sales".into()],
            description: Some("After refunds.".into()),
            target: Target::Metric {
                file: "orders.csv".into(),
                query: MetricQuery {
                    op: Op::Sum,
                    measure: Some(measure.into()),
                    filters: vec![Filter {
                        column: "status".into(),
                        op: FilterOp::IsNot,
                        value: "refund".into(),
                    }],
                },
            },
            status: Status::Confirmed,
        }
    }

    #[test]
    fn the_card_lists_saves_edits_and_deletes_with_undo() {
        let (st, p, dir) = state();
        let v = list(&st, p).unwrap();
        assert!(v.definitions.is_empty());
        let cols: Vec<&str> = v.files[0].columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(cols, ["order_id", "amount", "status", "customer_name"]);
        assert_eq!(v.files[0].columns[1].kind, "number");

        // A typo is caught against the file, nothing saved.
        let e = save(&st, p, None, revenue("amout")).unwrap_err();
        assert!(
            e.message.contains("no column \"amout\"") && e.message.contains("amount"),
            "{}",
            e.message
        );
        assert!(list(&st, p).unwrap().definitions.is_empty());

        let r = save(&st, p, None, revenue("amount")).unwrap();
        assert_eq!(
            r.words,
            "Sum of amount in orders.csv, where status is not refund"
        );
        assert_eq!((r.status, r.source.kind), (Status::Confirmed, "added"));
        assert!(r.unusable.is_none());

        // The person's edit stays confirmed and keeps the old one (the owner's Q4).
        let mut edit = revenue("amount");
        edit.description = Some("Money after refunds.".into());
        let e = save(&st, p, Some(r.id), edit).unwrap();
        assert_eq!((e.status, e.versions.len()), (Status::Confirmed, 1));

        let d = set_status(&st, p, r.id, Status::Draft).unwrap();
        assert_eq!(d.status, Status::Draft);

        let token = delete(&st, p, r.id).unwrap().undo;
        assert!(list(&st, p).unwrap().definitions.is_empty());
        assert!(
            restore(&st, Id::new(), token).is_err(),
            "another project can't take it"
        );
        let token = delete(&st, p, restore_after_fail(&st, p)).unwrap().undo;
        let back = restore(&st, p, token).unwrap();
        assert_eq!(back.name, "Revenue");
        assert!(restore(&st, p, token).is_err(), "once");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// After a refused restore the definition is gone for good; add it again for the next
    /// step of the test.
    fn restore_after_fail(st: &AppState, p: Id) -> Id {
        save(st, p, None, revenue("amount")).unwrap().id
    }

    #[test]
    fn a_definition_that_stops_fitting_is_flagged_not_dropped() {
        let (st, p, dir) = state();
        let term = DefinitionInput {
            name: "Customer".into(),
            synonyms: vec![],
            description: None,
            target: Target::Term {
                column: Some(ColumnRef {
                    file: "orders.csv".into(),
                    column: "customer_name".into(),
                }),
            },
            status: Status::Confirmed,
        };
        save(&st, p, None, term).unwrap();
        // The file goes from the project.
        {
            let db = st.db().unwrap();
            let f = dn_store::project::list_files(&db, p).unwrap().remove(0);
            dn_store::project::delete_file(&db, p, f.id).unwrap();
        }
        let v = list(&st, p).unwrap();
        assert_eq!(v.definitions.len(), 1);
        assert!(
            v.definitions[0]
                .unusable
                .as_deref()
                .unwrap()
                .contains("isn't one of")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
