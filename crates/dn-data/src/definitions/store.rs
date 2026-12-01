//! Definitions as rows (`data_def_` tables), one per definition with its earlier versions,
//! through the connection the app passes in. Every write checks the definition
//! ([`Body::cleaned`]) and the project's limits, and happens in one transaction.
//!
//! Only the person's actions reach these functions: the app calls them from its IPC handlers
//! for the project's page and the suggestion card, never from a tool.

use super::{Body, Definition, Invalid, MAX_DEFINITIONS, MAX_VERSIONS, Status};
use dn_core::Id;
use rusqlite::{Connection, OptionalExtension, params};

pub fn migrations() -> &'static [&'static str] {
    &[r#"
CREATE TABLE data_def_definitions (
    id         TEXT PRIMARY KEY NOT NULL,
    project_id TEXT NOT NULL,
    -- The name, lowercased: one definition per name in a project.
    name_key   TEXT NOT NULL,
    -- JSON of definitions::Body (the definition as it is now).
    body       TEXT NOT NULL,
    -- JSON array of earlier Body values, newest first.
    versions   TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE UNIQUE INDEX data_def_definitions_by_name ON data_def_definitions (project_id, name_key);
"#]
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Invalid(#[from] Invalid),
    #[error("There's already a definition called \"{0}\". Edit that one, or choose another name.")]
    Duplicate(String),
    #[error("A project can have at most {MAX_DEFINITIONS} definitions.")]
    TooMany,
    #[error("That definition no longer exists.")]
    NotFound,
    #[error("couldn't read or save the definitions: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("a stored definition can't be read: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).expect("definitions always serialise")
}

fn row(id: String, body: String, versions: String) -> Result<Definition> {
    let id: Id = serde_json::from_value(serde_json::Value::String(id))
        .map_err(|e| StoreError::Corrupt(e.to_string()))?;
    Ok(Definition {
        id,
        body: serde_json::from_str(&body).map_err(|e| StoreError::Corrupt(e.to_string()))?,
        versions: serde_json::from_str(&versions)
            .map_err(|e| StoreError::Corrupt(e.to_string()))?,
    })
}

fn id_text(id: Id) -> String {
    id.0.to_string()
}

/// The project's definitions, by name.
pub fn list(conn: &Connection, project: Id) -> Result<Vec<Definition>> {
    let mut stmt = conn.prepare(
        "SELECT id, body, versions FROM data_def_definitions WHERE project_id = ?1 ORDER BY name_key",
    )?;
    let rows = stmt.query_map(params![id_text(project)], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    rows.map(|r| {
        let (id, body, versions) = r?;
        row(id, body, versions)
    })
    .collect()
}

pub fn get(conn: &Connection, project: Id, id: Id) -> Result<Definition> {
    conn.query_row(
        "SELECT id, body, versions FROM data_def_definitions WHERE project_id = ?1 AND id = ?2",
        params![id_text(project), id_text(id)],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        },
    )
    .optional()?
    .ok_or(StoreError::NotFound)
    .and_then(|(id, body, versions)| row(id, body, versions))
}

fn name_taken(conn: &Connection, project: Id, name: &str, except: Option<Id>) -> Result<bool> {
    let found: Option<String> = conn
        .query_row(
            "SELECT id FROM data_def_definitions WHERE project_id = ?1 AND name_key = ?2",
            params![id_text(project), key(name)],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some_and(|f| except.is_none_or(|e| f != id_text(e))))
}

fn count(conn: &Connection, project: Id) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*) FROM data_def_definitions WHERE project_id = ?1",
        params![id_text(project)],
        |r| r.get(0),
    )?;
    Ok(usize::try_from(n).unwrap_or(usize::MAX))
}

/// Adds a definition the person wrote or accepted. `now_ms` is the time it's saved.
pub fn add(conn: &mut Connection, project: Id, body: &Body, now_ms: i64) -> Result<Definition> {
    let body = Body {
        set_at_ms: now_ms,
        ..body.cleaned()?
    };
    let tx = conn.transaction()?;
    if name_taken(&tx, project, &body.name, None)? {
        return Err(StoreError::Duplicate(body.name));
    }
    if count(&tx, project)? >= MAX_DEFINITIONS {
        return Err(StoreError::TooMany);
    }
    let def = Definition {
        id: Id::new(),
        body,
        versions: vec![],
    };
    tx.execute(
        "INSERT INTO data_def_definitions (id, project_id, name_key, body, versions, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, '[]', ?5, ?5)",
        params![
            id_text(def.id),
            id_text(project),
            key(&def.body.name),
            json(&def.body),
            now_ms
        ],
    )?;
    tx.commit()?;
    Ok(def)
}

/// Replaces a definition with the person's edit; the old one becomes its newest earlier
/// version (at most [`MAX_VERSIONS`]).
pub fn edit(
    conn: &mut Connection,
    project: Id,
    id: Id,
    body: &Body,
    now_ms: i64,
) -> Result<Definition> {
    let body = Body {
        set_at_ms: now_ms,
        ..body.cleaned()?
    };
    let tx = conn.transaction()?;
    let mut def = get(&tx, project, id)?;
    if name_taken(&tx, project, &body.name, Some(id))? {
        return Err(StoreError::Duplicate(body.name));
    }
    let old = std::mem::replace(&mut def.body, body);
    def.versions.insert(0, old);
    def.versions.truncate(MAX_VERSIONS);
    write(&tx, project, &def, now_ms)?;
    tx.commit()?;
    Ok(def)
}

/// Confirms a draft or marks a confirmed definition as a draft, as the person chose.
pub fn set_status(
    conn: &mut Connection,
    project: Id,
    id: Id,
    status: Status,
    now_ms: i64,
) -> Result<Definition> {
    let def = get(conn, project, id)?;
    if def.body.status == status {
        return Ok(def);
    }
    let body = Body {
        status,
        ..def.body.clone()
    };
    edit(conn, project, id, &body, now_ms)
}

fn write(conn: &Connection, project: Id, def: &Definition, now_ms: i64) -> Result<()> {
    let n = conn.execute(
        "UPDATE data_def_definitions SET name_key = ?3, body = ?4, versions = ?5, updated_at = ?6
         WHERE project_id = ?1 AND id = ?2",
        params![
            id_text(project),
            id_text(def.id),
            key(&def.body.name),
            json(&def.body),
            json(&def.versions),
            now_ms
        ],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

/// Deletes a definition and returns it, for Undo ([`restore`]).
pub fn delete(conn: &mut Connection, project: Id, id: Id) -> Result<Definition> {
    let tx = conn.transaction()?;
    let def = get(&tx, project, id)?;
    tx.execute(
        "DELETE FROM data_def_definitions WHERE project_id = ?1 AND id = ?2",
        params![id_text(project), id_text(id)],
    )?;
    tx.commit()?;
    Ok(def)
}

/// Puts back a definition [`delete`] returned (Undo), with its id and versions.
pub fn restore(conn: &mut Connection, project: Id, def: &Definition, now_ms: i64) -> Result<()> {
    let body = def.body.cleaned()?;
    let tx = conn.transaction()?;
    if name_taken(&tx, project, &body.name, None)? {
        return Err(StoreError::Duplicate(body.name));
    }
    if count(&tx, project)? >= MAX_DEFINITIONS {
        return Err(StoreError::TooMany);
    }
    let mut versions = def.versions.clone();
    versions.truncate(MAX_VERSIONS);
    tx.execute(
        "INSERT INTO data_def_definitions (id, project_id, name_key, body, versions, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![
            id_text(def.id),
            id_text(project),
            key(&body.name),
            json(&body),
            json(&versions),
            now_ms
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// Replaces all of a project's definitions with `defs` (an import the person chose), in one
/// transaction: every one is checked first, and on any error nothing changes.
pub fn replace_all(
    conn: &mut Connection,
    project: Id,
    defs: &[Definition],
    now_ms: i64,
) -> Result<()> {
    if defs.len() > MAX_DEFINITIONS {
        return Err(StoreError::TooMany);
    }
    let mut seen = std::collections::HashSet::new();
    let mut clean = Vec::with_capacity(defs.len());
    for d in defs {
        let body = d.body.cleaned()?;
        if !seen.insert(key(&body.name)) {
            return Err(StoreError::Duplicate(body.name));
        }
        let mut versions = d.versions.clone();
        versions.truncate(MAX_VERSIONS);
        clean.push((d.id, body, versions));
    }
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM data_def_definitions WHERE project_id = ?1",
        params![id_text(project)],
    )?;
    for (id, body, versions) in clean {
        // The same document imported into a second project keeps that project's ids apart.
        let taken: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM data_def_definitions WHERE id = ?1",
                params![id_text(id)],
                |r| r.get(0),
            )
            .optional()?;
        let id = if taken.is_some() { Id::new() } else { id };
        tx.execute(
            "INSERT INTO data_def_definitions (id, project_id, name_key, body, versions, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![
                id_text(id),
                id_text(project),
                key(&body.name),
                json(&body),
                json(&versions),
                now_ms
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Deletes all of a project's definitions (the project was deleted). Returns how many.
pub fn delete_project(conn: &Connection, project: Id) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM data_def_definitions WHERE project_id = ?1",
        params![id_text(project)],
    )?)
}
