// SPDX-License-Identifier: Elastic-2.0
//! The installed apps, in `artifact_app_installed` (dn-artifacts owns the table's migration,
//! so a database keeps one history in either build). An app is a pinned version of an
//! artifact, with its name and tile colour, and where its shortcut was written.
//!
//! Remove only marks the record (`removed_at`), so it can be undone during the Undo period;
//! `purge_removed` deletes what has passed it. A record never holds content: the pinned
//! version is read from the artifact store, which keeps an artifact that has a live app.

use crate::name::{NameError, check_name};
use dn_artifacts::{ArtifactError, ArtifactStore};
use dn_core::Id;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The tile colours an app can have: the app's own tokens, never an image.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tile {
    Accent,
    Success,
    Local,
    Warning,
    Danger,
    Muted,
}

impl Tile {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accent => "accent",
            Self::Success => "success",
            Self::Local => "local",
            Self::Warning => "warning",
            Self::Danger => "danger",
            Self::Muted => "muted",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "accent" => Self::Accent,
            "success" => Self::Success,
            "local" => Self::Local,
            "warning" => Self::Warning,
            "danger" => Self::Danger,
            "muted" => Self::Muted,
            _ => return None,
        })
    }
}

#[derive(Debug, Error)]
pub enum RecordsError {
    #[error(transparent)]
    Name(#[from] NameError),
    #[error("this artifact is already installed as an app")]
    AlreadyInstalled,
    #[error("that app isn't installed")]
    NotInstalled,
    /// The artifact, or the version an app is pinned to, no longer exists.
    #[error("the artifact or its version is gone")]
    SourceMissing,
    #[error("the artifact store couldn't be read: {0}")]
    Store(String),
    #[error("the apps' records couldn't be read: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("a record is damaged: {0}")]
    Damaged(String),
}

/// One installed app.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstalledApp {
    pub id: Id,
    pub artifact_id: Id,
    /// The pinned version.
    pub version_n: u32,
    pub name: String,
    pub tile: Tile,
    pub installed_at: i64,
    /// Where the shortcut was written; `None` when it has none.
    pub shortcut: Option<String>,
}

const COLUMNS: &str = "id, artifact_id, version_n, name, tile, installed_at, shortcut";

fn app_from(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<InstalledApp, RecordsError>> {
    let id: String = r.get(0)?;
    let artifact: String = r.get(1)?;
    let tile: String = r.get(4)?;
    let parse = |s: &str| {
        s.parse()
            .map(Id)
            .map_err(|_| RecordsError::Damaged(format!("id {s:?}")))
    };
    Ok((|| {
        Ok(InstalledApp {
            id: parse(&id)?,
            artifact_id: parse(&artifact)?,
            version_n: r.get::<_, u32>(2)?,
            name: r.get(3)?,
            tile: Tile::parse(&tile)
                .ok_or_else(|| RecordsError::Damaged(format!("tile {tile:?}")))?,
            installed_at: r.get(5)?,
            shortcut: r.get(6)?,
        })
    })())
}

/// A violation of the one-live-app-per-artifact index is "already installed".
fn constraint_is_already_installed(e: rusqlite::Error) -> RecordsError {
    match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            RecordsError::AlreadyInstalled
        }
        e => RecordsError::Db(e),
    }
}

pub struct Records<'c> {
    conn: &'c Connection,
}

impl<'c> Records<'c> {
    pub fn new(conn: &'c Connection) -> Self {
        Self { conn }
    }

    /// That `artifact_id` still has `version_n`. `live` also refuses an artifact the person
    /// deleted and that is waiting to be purged: a new app or pin can't name it, while an app
    /// that was already installed keeps its deleted artifact (restore passes `false`).
    fn source_exists(
        &self,
        artifact_id: Id,
        version_n: u32,
        live: bool,
    ) -> Result<(), RecordsError> {
        let store = ArtifactStore::new(self.conn);
        match store.version(artifact_id, version_n) {
            Ok(_) => {}
            Err(ArtifactError::VersionNotFound { .. }) => return Err(RecordsError::SourceMissing),
            Err(e) => return Err(RecordsError::Store(e.to_string())),
        }
        if live
            && store
                .is_removed(artifact_id)
                .map_err(|e| RecordsError::Store(e.to_string()))?
        {
            return Err(RecordsError::SourceMissing);
        }
        Ok(())
    }

    /// Installs `artifact_id` at `version_n`. The name goes through [`check_name`]. One live
    /// app per artifact. `now` is Unix seconds.
    pub fn install(
        &self,
        artifact_id: Id,
        version_n: u32,
        name: &str,
        tile: Tile,
        now: i64,
    ) -> Result<InstalledApp, RecordsError> {
        let name = check_name(name)?;
        self.source_exists(artifact_id, version_n, true)?;
        if self.for_artifact(artifact_id)?.is_some() {
            return Err(RecordsError::AlreadyInstalled);
        }
        let id = Id::new();
        self.conn
            .execute(
                "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id.to_string(), artifact_id.to_string(), version_n, name, tile.as_str(), now],
            )
            .map_err(constraint_is_already_installed)?;
        Ok(InstalledApp {
            id,
            artifact_id,
            version_n,
            name,
            tile,
            installed_at: now,
            shortcut: None,
        })
    }

    /// The live apps, newest first.
    pub fn list(&self) -> Result<Vec<InstalledApp>, RecordsError> {
        let mut st = self.conn.prepare(&format!(
            "SELECT {COLUMNS} FROM artifact_app_installed WHERE removed_at IS NULL
             ORDER BY installed_at DESC, id"
        ))?;
        let rows = st.query_map([], app_from)?;
        rows.map(|r| r?).collect()
    }

    /// A live app by id: the only lookup a link uses. A removed or unknown id is `None`.
    pub fn get(&self, id: Id) -> Result<Option<InstalledApp>, RecordsError> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM artifact_app_installed WHERE id = ?1 AND removed_at IS NULL"),
                [id.to_string()],
                app_from,
            )
            .optional()?
            .transpose()
    }

    pub fn for_artifact(&self, artifact_id: Id) -> Result<Option<InstalledApp>, RecordsError> {
        self.conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM artifact_app_installed WHERE artifact_id = ?1 AND removed_at IS NULL"),
                [artifact_id.to_string()],
                app_from,
            )
            .optional()?
            .transpose()
    }

    pub fn set_shortcut(&self, id: Id, shortcut: Option<&str>) -> Result<(), RecordsError> {
        self.changed(self.conn.execute(
            "UPDATE artifact_app_installed SET shortcut = ?2 WHERE id = ?1 AND removed_at IS NULL",
            params![id.to_string(), shortcut],
        )?)
    }

    /// Moves the pin to another version, when the person chose to update.
    pub fn pin(&self, id: Id, version_n: u32) -> Result<(), RecordsError> {
        let app = self.get(id)?.ok_or(RecordsError::NotInstalled)?;
        self.source_exists(app.artifact_id, version_n, true)?;
        self.changed(self.conn.execute(
            "UPDATE artifact_app_installed SET version_n = ?2 WHERE id = ?1 AND removed_at IS NULL",
            params![id.to_string(), version_n],
        )?)
    }

    /// Remove: hidden at once, kept until [`Self::purge_removed`] so it can be undone.
    pub fn remove(&self, id: Id, now: i64) -> Result<(), RecordsError> {
        self.changed(self.conn.execute(
            "UPDATE artifact_app_installed SET removed_at = ?2 WHERE id = ?1 AND removed_at IS NULL",
            params![id.to_string(), now],
        )?)
    }

    /// Undo a Remove. Refused when the artifact has another live app meanwhile.
    pub fn restore(&self, id: Id) -> Result<InstalledApp, RecordsError> {
        let (artifact, version_n): (String, u32) = self
            .conn
            .query_row(
                "SELECT artifact_id, version_n FROM artifact_app_installed
                 WHERE id = ?1 AND removed_at IS NOT NULL",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(RecordsError::NotInstalled)?;
        let artifact: Id = artifact
            .parse()
            .map(Id)
            .map_err(|_| RecordsError::Damaged(artifact))?;
        // The artifact may have been purged during the Undo period.
        self.source_exists(artifact, version_n, false)?;
        if self.for_artifact(artifact)?.is_some() {
            return Err(RecordsError::AlreadyInstalled);
        }
        self.conn
            .execute(
                "UPDATE artifact_app_installed SET removed_at = NULL WHERE id = ?1",
                [id.to_string()],
            )
            .map_err(constraint_is_already_installed)?;
        self.get(id)?.ok_or(RecordsError::NotInstalled)
    }

    /// Deletes what was removed at or before `cutoff` (Unix seconds). Returns the shortcuts of
    /// the deleted records, so the caller can take the files away.
    pub fn purge_removed(&self, cutoff: i64) -> Result<Vec<String>, RecordsError> {
        let mut st = self.conn.prepare(
            "SELECT shortcut FROM artifact_app_installed
             WHERE removed_at IS NOT NULL AND removed_at <= ?1 AND shortcut IS NOT NULL",
        )?;
        let shortcuts = st
            .query_map([cutoff], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        self.conn.execute(
            "DELETE FROM artifact_app_installed WHERE removed_at IS NOT NULL AND removed_at <= ?1",
            [cutoff],
        )?;
        Ok(shortcuts)
    }

    fn changed(&self, n: usize) -> Result<(), RecordsError> {
        if n == 0 {
            Err(RecordsError::NotInstalled)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_artifacts::OpContext;
    use dn_core::artifact::ArtifactType;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for m in dn_artifacts::migrations() {
            c.execute_batch(m).unwrap();
        }
        c
    }

    /// A real artifact with `versions` versions.
    fn artifact(c: &Connection, versions: u32) -> Id {
        let s = ArtifactStore::new(c);
        let conv = Id::new();
        let id = s
            .create(
                conv,
                &ArtifactType::Html,
                "Snake",
                "<p>a</p>",
                &[],
                &[],
                &OpContext::user(),
            )
            .unwrap()
            .artifact_id;
        for n in 1..versions {
            s.update(
                conv,
                id,
                None,
                &format!("<p>{}</p>", "a".repeat(n as usize)),
                &format!("<p>{}</p>", "a".repeat(n as usize + 1)),
                &OpContext::user(),
            )
            .unwrap();
        }
        id
    }

    #[test]
    fn install_list_and_get() {
        let c = db();
        let r = Records::new(&c);
        let art = artifact(&c, 2);
        let app = r.install(art, 2, "  Snake ", Tile::Accent, 10).unwrap();
        assert_eq!(app.name, "Snake");
        assert_eq!(r.list().unwrap(), vec![app.clone()]);
        assert_eq!(r.get(app.id).unwrap(), Some(app.clone()));
        assert_eq!(r.for_artifact(art).unwrap(), Some(app));
        assert_eq!(r.get(Id::new()).unwrap(), None);
    }

    #[test]
    fn a_bad_name_and_a_second_install_are_refused() {
        let c = db();
        let r = Records::new(&c);
        let art = artifact(&c, 1);
        assert!(matches!(
            r.install(art, 1, "Almend Notes", Tile::Accent, 1),
            Err(RecordsError::Name(NameError::Reserved))
        ));
        r.install(art, 1, "Notes", Tile::Muted, 1).unwrap();
        assert!(matches!(
            r.install(art, 1, "Notes 2", Tile::Muted, 2),
            Err(RecordsError::AlreadyInstalled)
        ));
    }

    #[test]
    fn install_and_pin_need_the_artifact_and_the_version_to_exist() {
        let c = db();
        let r = Records::new(&c);
        assert!(matches!(
            r.install(Id::new(), 1, "Ghost", Tile::Accent, 1),
            Err(RecordsError::SourceMissing)
        ));
        let art = artifact(&c, 1);
        assert!(matches!(
            r.install(art, 2, "Snake", Tile::Accent, 1),
            Err(RecordsError::SourceMissing)
        ));
        let app = r.install(art, 1, "Snake", Tile::Accent, 1).unwrap();
        assert!(matches!(r.pin(app.id, 2), Err(RecordsError::SourceMissing)));
        assert_eq!(r.get(app.id).unwrap().unwrap().version_n, 1);
    }

    #[test]
    fn a_deleted_artifact_waiting_to_be_purged_can_not_be_installed_or_pinned() {
        let c = db();
        let r = Records::new(&c);
        let s = ArtifactStore::new(&c);
        let gone = artifact(&c, 2);
        s.remove(s.get(gone).unwrap().conversation_id, gone)
            .unwrap();
        assert!(matches!(
            r.install(gone, 1, "Snake", Tile::Accent, 1),
            Err(RecordsError::SourceMissing)
        ));
        // An app installed first keeps working when its artifact is deleted, and can be restored.
        let kept = artifact(&c, 2);
        let app = r.install(kept, 1, "Kept", Tile::Accent, 1).unwrap();
        s.remove(s.get(kept).unwrap().conversation_id, kept)
            .unwrap();
        assert!(matches!(r.pin(app.id, 2), Err(RecordsError::SourceMissing)));
        r.remove(app.id, 2).unwrap();
        assert_eq!(r.restore(app.id).unwrap().id, app.id);
    }

    #[test]
    fn remove_hides_undo_restores_and_purge_deletes() {
        let c = db();
        let r = Records::new(&c);
        let app = r
            .install(artifact(&c, 1), 1, "Snake", Tile::Local, 1)
            .unwrap();
        r.set_shortcut(app.id, Some("/x/Snake.webloc")).unwrap();
        r.remove(app.id, 100).unwrap();
        assert!(r.list().unwrap().is_empty());
        assert_eq!(
            r.get(app.id).unwrap(),
            None,
            "a link to a removed app finds nothing"
        );
        assert!(matches!(
            r.remove(app.id, 101),
            Err(RecordsError::NotInstalled)
        ));
        let back = r.restore(app.id).unwrap();
        assert_eq!(back.shortcut.as_deref(), Some("/x/Snake.webloc"));
        r.remove(app.id, 200).unwrap();
        assert!(r.purge_removed(199).unwrap().is_empty(), "not yet");
        assert_eq!(
            r.purge_removed(200).unwrap(),
            vec!["/x/Snake.webloc".to_string()]
        );
        assert!(matches!(r.restore(app.id), Err(RecordsError::NotInstalled)));
    }

    #[test]
    fn restore_is_refused_when_the_artifact_was_purged_during_the_undo_period() {
        let c = db();
        let r = Records::new(&c);
        let art = artifact(&c, 1);
        let app = r.install(art, 1, "Snake", Tile::Accent, 1).unwrap();
        r.remove(app.id, 2).unwrap();
        // The artifact is deleted and purged while the app sits in its Undo period.
        let s = ArtifactStore::new(&c);
        s.remove(s.get(art).unwrap().conversation_id, art).unwrap();
        assert_eq!(s.purge_removed().unwrap(), 1);
        assert!(matches!(
            r.restore(app.id),
            Err(RecordsError::SourceMissing)
        ));
        assert_eq!(r.get(app.id).unwrap(), None, "still removed");
    }

    #[test]
    fn restore_is_refused_when_the_artifact_was_installed_again() {
        let c = db();
        let r = Records::new(&c);
        let art = artifact(&c, 1);
        let first = r.install(art, 1, "Snake", Tile::Accent, 1).unwrap();
        r.remove(first.id, 2).unwrap();
        r.install(art, 1, "Snake", Tile::Accent, 3).unwrap();
        assert!(matches!(
            r.restore(first.id),
            Err(RecordsError::AlreadyInstalled)
        ));
    }

    #[test]
    fn a_unique_index_violation_on_restore_is_already_installed() {
        let c = db();
        let art = artifact(&c, 1);
        let r = Records::new(&c);
        let first = r.install(art, 1, "Snake", Tile::Accent, 1).unwrap();
        r.remove(first.id, 2).unwrap();
        // A second live app for the artifact made behind the guard's back (another connection).
        c.execute(
            "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
             VALUES ('other', ?1, 1, 'X', 'accent', 0)",
            [art.to_string()],
        )
        .unwrap();
        assert!(matches!(
            constraint_is_already_installed(
                c.execute(
                    "UPDATE artifact_app_installed SET removed_at = NULL WHERE id = ?1",
                    [first.id.to_string()]
                )
                .unwrap_err()
            ),
            RecordsError::AlreadyInstalled
        ));
    }

    #[test]
    fn pin_moves_the_version() {
        let c = db();
        let r = Records::new(&c);
        let app = r
            .install(artifact(&c, 4), 1, "Snake", Tile::Danger, 1)
            .unwrap();
        r.pin(app.id, 4).unwrap();
        assert_eq!(r.get(app.id).unwrap().unwrap().version_n, 4);
        assert!(matches!(
            r.pin(Id::new(), 2),
            Err(RecordsError::NotInstalled)
        ));
    }

    #[test]
    fn the_table_itself_allows_one_live_app_per_artifact() {
        let c = db();
        let sql = "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
                   VALUES (?1, 'a', 1, 'X', 'accent', 0)";
        c.execute(sql, ["one"]).unwrap();
        assert!(c.execute(sql, ["two"]).is_err());
    }

    #[test]
    fn a_damaged_record_is_an_error_not_a_skipped_row() {
        let c = db();
        c.execute(
            "INSERT INTO artifact_app_installed (id, artifact_id, version_n, name, tile, installed_at)
             VALUES ('not-an-id', 'x', 1, 'X', 'accent', 0)",
            [],
        )
        .unwrap();
        assert!(matches!(
            Records::new(&c).list(),
            Err(RecordsError::Damaged(_))
        ));
    }
}
