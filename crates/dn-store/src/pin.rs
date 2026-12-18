//! Pins (#1141): a person keeps a project in the sidebar, or a chat at the top of its
//! project's chat list, by pinning it.
//!
//! A pin belongs to this computer, like the sidebar it shapes. It lives in its own table, so
//! pinning never touches a chat or a project: their `updated_at` (which orders the chat
//! list) stays as it was, no sync row is logged for the pin, and sync neither carries nor
//! overwrites it. Deleting a chat or project only hides its pin; restoring brings it back.
//! A purged row takes its pin with it, through the triggers in [`MIGRATION`].

use crate::chat::parse_id;
use crate::{Result, StoreError, now_ms};
use dn_core::Id;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

/// dn-store migration (in the `store` set): the pins, and their removal with the row they
/// pin when it is purged.
pub(crate) const MIGRATION: &str = "
CREATE TABLE store_pins (
    kind      TEXT    NOT NULL CHECK (kind IN ('project', 'chat')),
    id        TEXT    NOT NULL,
    pinned_at INTEGER NOT NULL,
    PRIMARY KEY (kind, id)
);

CREATE TRIGGER store_pins_project_purged AFTER DELETE ON store_projects
BEGIN DELETE FROM store_pins WHERE kind = 'project' AND id = OLD.id; END;
CREATE TRIGGER store_pins_chat_purged AFTER DELETE ON store_conversations
BEGIN DELETE FROM store_pins WHERE kind = 'chat' AND id = OLD.id; END;
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    Project,
    Chat,
}

impl PinKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Chat => "chat",
        }
    }
}

/// The live projects and chats that are pinned, most recently pinned first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    pub projects: Vec<Id>,
    pub chats: Vec<Id>,
}

/// Pins or unpins a live project or chat. Pinning what is already pinned, or unpinning what
/// is not, changes nothing. An incognito chat can't be pinned: it is gone when it closes.
pub fn set_pinned(conn: &Connection, kind: PinKind, id: Id, pinned: bool) -> Result<()> {
    let live: bool = match kind {
        PinKind::Project => conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM store_projects WHERE id = ?1 AND deleted_at IS NULL)",
            [id.to_string()],
            |r| r.get(0),
        )?,
        PinKind::Chat => conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM store_conversations
                           WHERE id = ?1 AND deleted_at IS NULL AND incognito = 0)",
            [id.to_string()],
            |r| r.get(0),
        )?,
    };
    if !live {
        return Err(StoreError::NotFound(format!("{} {id}", kind.as_str())));
    }
    if pinned {
        conn.execute(
            "INSERT OR IGNORE INTO store_pins (kind, id, pinned_at) VALUES (?1, ?2, ?3)",
            params![kind.as_str(), id.to_string(), now_ms()],
        )?;
    } else {
        conn.execute(
            "DELETE FROM store_pins WHERE kind = ?1 AND id = ?2",
            params![kind.as_str(), id.to_string()],
        )?;
    }
    Ok(())
}

/// Every pin whose project or chat is live.
pub fn list_pins(conn: &Connection) -> Result<Pins> {
    let mut out = Pins::default();
    let mut stmt = conn.prepare(
        "SELECT p.kind, p.id FROM store_pins p
         WHERE (p.kind = 'project' AND EXISTS (
                    SELECT 1 FROM store_projects x WHERE x.id = p.id AND x.deleted_at IS NULL))
            OR (p.kind = 'chat' AND EXISTS (
                    SELECT 1 FROM store_conversations x
                    WHERE x.id = p.id AND x.deleted_at IS NULL))
         ORDER BY p.pinned_at DESC, p.id",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(r) = rows.next()? {
        let id = parse_id(&r.get::<_, String>(1)?)?;
        match r.get::<_, String>(0)?.as_str() {
            "project" => out.projects.push(id),
            _ => out.chats.push(id),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{
        create_conversation, create_conversation_in, create_conversation_with, delete_conversation,
        get_conversation, restore_conversation,
    };
    use crate::project::{create_project, delete_project, purge_deleted, restore_project};
    use crate::sync_rows;

    fn db() -> Connection {
        crate::open_in_memory(&[]).unwrap()
    }

    #[test]
    fn pin_and_unpin_a_project_and_a_chat() {
        let c = db();
        let p = create_project(&c, "Reading group").unwrap();
        let chat = create_conversation_in(&c, "Notes", Some(p.id)).unwrap();
        assert_eq!(list_pins(&c).unwrap(), Pins::default());

        set_pinned(&c, PinKind::Project, p.id, true).unwrap();
        set_pinned(&c, PinKind::Chat, chat.id, true).unwrap();
        // Pinning twice is not an error and keeps one pin.
        set_pinned(&c, PinKind::Project, p.id, true).unwrap();
        let pins = list_pins(&c).unwrap();
        assert_eq!(pins.projects, vec![p.id]);
        assert_eq!(pins.chats, vec![chat.id]);

        set_pinned(&c, PinKind::Project, p.id, false).unwrap();
        set_pinned(&c, PinKind::Project, p.id, false).unwrap();
        let pins = list_pins(&c).unwrap();
        assert!(pins.projects.is_empty());
        assert_eq!(pins.chats, vec![chat.id]);
    }

    #[test]
    fn the_most_recently_pinned_comes_first() {
        let c = db();
        let a = create_project(&c, "A").unwrap();
        let b = create_project(&c, "B").unwrap();
        set_pinned(&c, PinKind::Project, a.id, true).unwrap();
        c.execute("UPDATE store_pins SET pinned_at = pinned_at - 1000", [])
            .unwrap();
        set_pinned(&c, PinKind::Project, b.id, true).unwrap();
        assert_eq!(list_pins(&c).unwrap().projects, vec![b.id, a.id]);
    }

    #[test]
    fn only_live_things_can_be_pinned() {
        let c = db();
        let p = create_project(&c, "P").unwrap();
        delete_project(&c, p.id).unwrap();
        assert!(matches!(
            set_pinned(&c, PinKind::Project, p.id, true),
            Err(StoreError::NotFound(_))
        ));
        assert!(matches!(
            set_pinned(&c, PinKind::Chat, Id::new(), true),
            Err(StoreError::NotFound(_))
        ));
        // A chat kind never matches a project's id, nor the other way round.
        let live = create_project(&c, "Live").unwrap();
        assert!(set_pinned(&c, PinKind::Chat, live.id, true).is_err());
        let incognito = create_conversation_with(&c, "x", None, true).unwrap();
        assert!(set_pinned(&c, PinKind::Chat, incognito.id, true).is_err());
    }

    #[test]
    fn a_deleted_project_or_chat_hides_its_pin_and_restoring_brings_it_back() {
        let c = db();
        let p = create_project(&c, "P").unwrap();
        let chat = create_conversation(&c, "C").unwrap();
        set_pinned(&c, PinKind::Project, p.id, true).unwrap();
        set_pinned(&c, PinKind::Chat, chat.id, true).unwrap();

        delete_project(&c, p.id).unwrap();
        delete_conversation(&c, chat.id).unwrap();
        assert_eq!(list_pins(&c).unwrap(), Pins::default());

        restore_project(&c, p.id).unwrap();
        restore_conversation(&c, chat.id).unwrap();
        let pins = list_pins(&c).unwrap();
        assert_eq!(pins.projects, vec![p.id]);
        assert_eq!(pins.chats, vec![chat.id]);
    }

    #[test]
    fn purging_removes_the_pin_with_the_row() {
        let c = db();
        let p = create_project(&c, "P").unwrap();
        let chat = create_conversation_in(&c, "C", Some(p.id)).unwrap();
        set_pinned(&c, PinKind::Project, p.id, true).unwrap();
        set_pinned(&c, PinKind::Chat, chat.id, true).unwrap();
        delete_project(&c, p.id).unwrap();
        purge_deleted(&c, i64::MAX).unwrap();
        crate::chat::purge_deleted(&c, i64::MAX).unwrap();
        let left: i64 = c
            .query_row("SELECT COUNT(*) FROM store_pins", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn pinning_leaves_the_chat_order_and_sync_alone() {
        let c = db();
        sync_rows::enable(&c).unwrap();
        let chat = create_conversation(&c, "C").unwrap();
        let before = get_conversation(&c, chat.id).unwrap();
        let log = |c: &Connection| -> i64 {
            c.query_row("SELECT COUNT(*) FROM store_sync_log", [], |r| r.get(0))
                .unwrap()
        };
        let logged = log(&c);
        set_pinned(&c, PinKind::Chat, chat.id, true).unwrap();
        set_pinned(&c, PinKind::Chat, chat.id, false).unwrap();
        // The chat's own row is untouched, so it keeps its place in the list, and nothing
        // is queued for sync.
        assert_eq!(get_conversation(&c, chat.id).unwrap(), before);
        assert_eq!(log(&c), logged);
    }

    #[test]
    fn the_migration_adds_the_table_to_an_existing_database() {
        // A database from before pins: every earlier migration applied, this one not yet.
        let mut c = Connection::open_in_memory().unwrap();
        let all = crate::migrations();
        // Found by position, so a migration appended after this one doesn't break the test.
        let at = all
            .iter()
            .position(|m| *m == MIGRATION)
            .expect("pins migration is listed");
        let earlier = &all[..at];
        crate::migrate::run_migrations(
            &mut c,
            &[crate::migrate::MigrationSet::new("store", earlier)],
        )
        .unwrap();
        let p = create_project(&c, "Old project").unwrap();
        assert!(c.prepare("SELECT 1 FROM store_pins").is_err());

        crate::migrate::run_migrations(&mut c, &[crate::migrate::MigrationSet::new("store", all)])
            .unwrap();
        assert_eq!(
            crate::migrate::applied_version(&c, "store").unwrap(),
            all.len() as i64
        );
        assert_eq!(list_pins(&c).unwrap(), Pins::default());
        set_pinned(&c, PinKind::Project, p.id, true).unwrap();
        assert_eq!(list_pins(&c).unwrap().projects, vec![p.id]);
    }
}
