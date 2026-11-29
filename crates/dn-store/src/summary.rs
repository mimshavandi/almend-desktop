//! A conversation's running summary (ADR-0020 §3, #510): what the model reads instead of
//! the messages before `first_verbatim`. One per conversation; a new one replaces it, so
//! the marker in the chat moves down. The messages themselves are never changed.
//!
//! The summary carries the origins of everything it summarises (ADR-0022 §2): removing an
//! origin's content removes the summary too ([`crate::retention::remove_by_origin`]), and
//! the next long turn summarises again from what's left.

use crate::{Result, StoreError, now_ms};
use dn_core::Id;
use dn_core::origin::Origins;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

pub(crate) const MIGRATION: &str = "
CREATE TABLE store_summaries (
    conversation_id TEXT    PRIMARY KEY NOT NULL
                            REFERENCES store_conversations (id) ON DELETE CASCADE,
    first_verbatim  TEXT    NOT NULL,
    text            TEXT    NOT NULL,
    origins         TEXT,
    model           TEXT    NOT NULL,
    updated_at      INTEGER NOT NULL
);
";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub conversation_id: Id,
    /// The first message the model still reads in full. Everything before it is in `text`.
    pub first_verbatim: Id,
    /// The summary, word for word as the model gets it. A model wrote it.
    pub text: String,
    pub origins: Origins,
    /// The model that wrote it (`ModelRef` string).
    pub model: String,
    pub updated_at: i64,
}

/// Keeps `s` as the conversation's summary, replacing an earlier one. Refused for a deleted
/// chat (`NotFound`), for a `first_verbatim` that isn't one of its messages, and for content
/// of an origin already removed (`OriginRemoved`).
pub fn set(conn: &Connection, s: &Summary) -> Result<()> {
    crate::retention::check_writable(conn, &s.origins)?;
    let tx = conn.unchecked_transaction()?;
    let live: bool = tx
        .query_row(
            "SELECT 1 FROM store_conversations WHERE id = ?1 AND deleted_at IS NULL",
            [s.conversation_id.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !live {
        return Err(StoreError::NotFound(format!(
            "conversation {}",
            s.conversation_id
        )));
    }
    let in_chat: bool = tx
        .query_row(
            "SELECT 1 FROM store_messages WHERE id = ?1 AND conversation_id = ?2",
            params![s.first_verbatim.to_string(), s.conversation_id.to_string()],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if !in_chat {
        return Err(StoreError::NotFound(format!(
            "message {} in conversation {}",
            s.first_verbatim, s.conversation_id
        )));
    }
    tx.execute(
        "INSERT INTO store_summaries
             (conversation_id, first_verbatim, text, origins, model, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (conversation_id) DO UPDATE SET
             first_verbatim = excluded.first_verbatim, text = excluded.text,
             origins = excluded.origins, model = excluded.model,
             updated_at = excluded.updated_at",
        params![
            s.conversation_id.to_string(),
            s.first_verbatim.to_string(),
            s.text,
            s.origins.to_json(),
            s.model,
            now_ms(),
        ],
    )?;
    tx.commit()?;
    Ok(())
}

/// The conversation's summary, if any (none for a deleted chat).
pub fn get(conn: &Connection, conversation_id: Id) -> Result<Option<Summary>> {
    let row: Option<(String, String, Option<String>, String, i64)> = conn
        .query_row(
            "SELECT s.first_verbatim, s.text, s.origins, s.model, s.updated_at
             FROM store_summaries s JOIN store_conversations c ON c.id = s.conversation_id
             WHERE s.conversation_id = ?1 AND c.deleted_at IS NULL",
            [conversation_id.to_string()],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let Some((first, text, origins, model, updated_at)) = row else {
        return Ok(None);
    };
    Ok(Some(Summary {
        conversation_id,
        first_verbatim: crate::chat::parse_id(&first)?,
        text,
        origins: Origins::from_json(origins.as_deref())
            .map_err(|e| StoreError::Invalid(e.to_string()))?,
        model,
        updated_at,
    }))
}

/// Forgets the conversation's summary: the model reads the whole chat again, or the next
/// long turn summarises it anew.
pub fn clear(conn: &Connection, conversation_id: Id) -> Result<()> {
    conn.execute(
        "DELETE FROM store_summaries WHERE conversation_id = ?1",
        [conversation_id.to_string()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{self, NewMessage};
    use crate::retention::{self, remove_by_origin, revoke_and_remove};
    use dn_core::origin::OriginId;

    fn chat_with(c: &Connection, incognito: bool) -> (Id, Vec<Id>) {
        let conv = chat::create_conversation_with(c, "t", None, incognito).unwrap();
        let ids = (0..3)
            .map(|i| {
                chat::add_message(c, conv.id, NewMessage::user_text(format!("m{i}")))
                    .unwrap()
                    .id
            })
            .collect();
        (conv.id, ids)
    }

    fn summary(conv: Id, first: Id, text: &str, origins: Origins) -> Summary {
        Summary {
            conversation_id: conv,
            first_verbatim: first,
            text: text.into(),
            origins,
            model: "local:qwen3-8b".into(),
            updated_at: 0,
        }
    }

    #[test]
    fn a_new_summary_replaces_the_last_and_the_marker_moves() {
        let c = crate::open_in_memory(&[]).unwrap();
        let (conv, ids) = chat_with(&c, false);
        assert_eq!(get(&c, conv).unwrap(), None);
        set(&c, &summary(conv, ids[1], "one", Origins::new())).unwrap();
        set(&c, &summary(conv, ids[2], "two", Origins::new())).unwrap();
        let s = get(&c, conv).unwrap().unwrap();
        assert_eq!((s.first_verbatim, s.text.as_str()), (ids[2], "two"));
        clear(&c, conv).unwrap();
        assert_eq!(get(&c, conv).unwrap(), None);
    }

    #[test]
    fn only_a_live_chat_and_its_own_message() {
        let c = crate::open_in_memory(&[]).unwrap();
        let (a, a_ids) = chat_with(&c, false);
        let (b, _) = chat_with(&c, false);
        assert!(matches!(
            set(&c, &summary(b, a_ids[1], "x", Origins::new())),
            Err(StoreError::NotFound(_))
        ));
        chat::delete_conversation(&c, a).unwrap();
        assert!(matches!(
            set(&c, &summary(a, a_ids[1], "x", Origins::new())),
            Err(StoreError::NotFound(_))
        ));
    }

    #[test]
    fn it_goes_with_its_origin_and_a_late_one_is_refused() {
        let mut c = crate::open_in_memory(&[]).unwrap();
        let (conv, ids) = chat_with(&c, false);
        let mail = OriginId::mcp("gmail").unwrap();
        let tag = Origins::one(mail.clone(), retention::stamp(&c, &mail).unwrap());
        set(&c, &summary(conv, ids[1], "from mail", tag.clone())).unwrap();
        assert!(
            retention::origins_present(&c)
                .unwrap()
                .iter()
                .any(|(o, _)| *o == mail),
            "the sweep sees the summary's origin"
        );
        revoke_and_remove(&mut c, &mail, &[remove_by_origin]).unwrap();
        assert_eq!(get(&c, conv).unwrap(), None);
        // A summary written from before the revocation, arriving after it.
        assert!(matches!(
            set(&c, &summary(conv, ids[1], "late", tag)),
            Err(StoreError::OriginRemoved(_))
        ));
    }

    #[test]
    fn an_edit_above_the_marker_removes_it() {
        let c = crate::open_in_memory(&[]).unwrap();
        let (conv, ids) = chat_with(&c, false);
        set(&c, &summary(conv, ids[2], "s", Origins::new())).unwrap();
        chat::truncate_from(&c, conv, ids[2]).unwrap();
        assert_eq!(get(&c, conv).unwrap(), None);
        // Cutting below the marker keeps it.
        let (conv, ids) = chat_with(&c, false);
        set(&c, &summary(conv, ids[1], "s", Origins::new())).unwrap();
        chat::truncate_from(&c, conv, ids[2]).unwrap();
        assert!(get(&c, conv).unwrap().is_some());
        // A deleted chat's summary isn't read.
        chat::delete_conversation(&c, conv).unwrap();
        assert_eq!(get(&c, conv).unwrap(), None);
    }

    #[test]
    fn it_goes_with_the_chat() {
        let c = crate::open_in_memory(&[]).unwrap();
        let (kept, k_ids) = chat_with(&c, false);
        let (gone, g_ids) = chat_with(&c, false);
        let (inc, i_ids) = chat_with(&c, true);
        set(&c, &summary(kept, k_ids[1], "k", Origins::new())).unwrap();
        set(&c, &summary(gone, g_ids[1], "g", Origins::new())).unwrap();
        set(&c, &summary(inc, i_ids[1], "i", Origins::new())).unwrap();
        chat::delete_conversation(&c, gone).unwrap();
        chat::purge_deleted(&c, i64::MAX).unwrap();
        chat::purge_incognito(&c).unwrap();
        assert_eq!(get(&c, gone).unwrap(), None);
        assert_eq!(get(&c, inc).unwrap(), None);
        assert!(get(&c, kept).unwrap().is_some());
        chat::delete_all(&c).unwrap();
        let n: i64 = c
            .query_row("SELECT count(*) FROM store_summaries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
