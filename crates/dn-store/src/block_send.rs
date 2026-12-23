//! Messages sent from an inline block (ADR-0034 §5 rule 4).
//!
//! A button or form in a block is written by the model, yet what a click sends enters the chat
//! as the person's own message. This table marks such a message (`from_block`), points to the
//! message that held the block, and keeps the **model-written** parts (a button's label, a
//! form's title and field labels) apart from what the person **typed**, so the model reads the
//! first as quoted, untrusted text and only the second as the person's words. It stays on this
//! computer, like the pins.

use crate::chat::{self, NewMessage, StoredMessage, parse_id};
use crate::{Result, StoreError};
use dn_core::Id;
use rusqlite::{Connection, params};
use std::collections::HashMap;

/// dn-store migration (in the `store` set).
pub(crate) const MIGRATION: &str = "
CREATE TABLE store_block_sends (
    message_id       TEXT PRIMARY KEY NOT NULL REFERENCES store_messages (id) ON DELETE CASCADE,
    holder_id        TEXT NOT NULL,
    call_id          TEXT NOT NULL,
    handler          TEXT NOT NULL CHECK (handler IN ('send_message', 'submit_form')),
    written_by_model TEXT NOT NULL,
    typed            TEXT NOT NULL,
    names            TEXT NOT NULL
);
-- A block is used once: a second send for the same call is refused here, whatever the window does.
CREATE UNIQUE INDEX store_block_sends_once ON store_block_sends (holder_id, call_id);
-- What a sent block holds (the model-written parts and what was typed) goes in the same step
-- that redacts the message that was sent or the one that held the block. Only the fact that
-- the block was used stays, so it stays locked.
CREATE TRIGGER store_block_sends_redact AFTER UPDATE OF redacted_at ON store_messages
WHEN NEW.redacted_at IS NOT NULL AND OLD.redacted_at IS NULL
BEGIN
    UPDATE store_block_sends SET written_by_model = '[]', typed = '[]', names = '[]'
     WHERE message_id = NEW.id OR holder_id = NEW.id;
END;
";

/// What a message sent from a block is made of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockSend {
    /// The assistant message that held the block.
    pub holder_id: Id,
    /// The `show_block` call in that message.
    pub call_id: String,
    /// `send_message` or `submit_form`.
    pub handler: String,
    /// The block's own words that the message repeats (button label, form title and field
    /// labels), in the order they appear in the message.
    pub written_by_model: Vec<String>,
    /// What the person typed (form values), in field order. Empty for a button.
    pub typed: Vec<String>,
    /// The form field each `typed` value answers, in the same order (empty for a button), so a
    /// reloaded chat can show what was sent.
    pub names: Vec<String>,
}

/// What a second send of the same block is told.
pub const ALREADY_USED: &str = "That block was already used.";

/// What a send from a block in a version that is not shown is told.
pub const NOT_SHOWN: &str = "That block is in a version of the chat that isn't shown.";

/// Whether the block of `call_id` in `holder_id` was already used.
pub fn already_sent(conn: &Connection, holder_id: Id, call_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM store_block_sends WHERE holder_id = ?1 AND call_id = ?2)",
        params![holder_id.to_string(), call_id],
        |r| r.get(0),
    )?)
}

/// Adds `message` (the person's, with the origins of the holder) and its marker in one
/// transaction: a second send of the same block, or a marker that can't be written, stores
/// nothing.
pub fn add_message(
    conn: &Connection,
    conversation_id: Id,
    message: NewMessage,
    send: &BlockSend,
) -> Result<StoredMessage> {
    // The check, the message and its marker are one step: a loser of a race, or a marker that
    // can't be written, leaves nothing behind.
    let tx = conn.unchecked_transaction()?;
    if already_sent(&tx, send.holder_id, &send.call_id)? {
        return Err(StoreError::Invalid(ALREADY_USED.into()));
    }
    let m = chat::insert_message_in(&tx, conversation_id, message, chat::Place::End)?;
    let written = serde_json::to_string(&send.written_by_model)?;
    let typed = serde_json::to_string(&send.typed)?;
    let names = serde_json::to_string(&send.names)?;
    tx.execute(
        "INSERT INTO store_block_sends
             (message_id, holder_id, call_id, handler, written_by_model, typed, names)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            m.id.to_string(),
            send.holder_id.to_string(),
            send.call_id,
            send.handler,
            written,
            typed,
            names
        ],
    )
    .map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _)
            if f.code == rusqlite::ErrorCode::ConstraintViolation
                && f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE =>
        {
            StoreError::Invalid(ALREADY_USED.into())
        }
        e => StoreError::from(e),
    })?;
    tx.commit()?;
    Ok(m)
}

/// The marker of one message, if it was sent from a block.
pub fn get(conn: &Connection, message_id: Id) -> Result<Option<BlockSend>> {
    Ok(for_messages(conn, "m.id = ?1", &message_id.to_string())?
        .into_iter()
        .next()
        .map(|(_, b)| b))
}

/// The markers of every message of a chat that was sent from a block, by message id.
pub fn for_conversation(conn: &Connection, conversation_id: Id) -> Result<HashMap<Id, BlockSend>> {
    Ok(
        for_messages(conn, "m.conversation_id = ?1", &conversation_id.to_string())?
            .into_iter()
            .collect(),
    )
}

fn for_messages(conn: &Connection, filter: &str, arg: &str) -> Result<Vec<(Id, BlockSend)>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT b.message_id, b.holder_id, b.handler, b.written_by_model, b.typed, b.call_id, b.names,
                m.redacted_at IS NOT NULL OR EXISTS (
                    SELECT 1 FROM store_messages h WHERE h.id = b.holder_id AND h.redacted_at IS NOT NULL)
           FROM store_block_sends b JOIN store_messages m ON m.id = b.message_id
          WHERE {filter}"
    ))?;
    let rows = stmt.query_map([arg], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, bool>(7)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, holder, handler, written, typed, call_id, names, redacted) = row?;
        // A redacted message, or one whose block was redacted, shows only that it was used.
        let blank = |s: String| if redacted { "[]".to_owned() } else { s };
        let (written, typed, names) = (blank(written), blank(typed), blank(names));
        out.push((
            parse_id(&id)?,
            BlockSend {
                holder_id: parse_id(&holder)?,
                call_id,
                handler,
                written_by_model: serde_json::from_str(&written)?,
                typed: serde_json::from_str(&typed)?,
                names: serde_json::from_str(&names)?,
            },
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::{MigrationSet, run_migrations};

    fn db() -> Connection {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        run_migrations(&mut c, &[MigrationSet::new("store", crate::migrations())]).unwrap();
        c
    }

    fn mark(holder: Id) -> BlockSend {
        BlockSend {
            holder_id: holder,
            call_id: "call-1".into(),
            handler: "submit_form".into(),
            written_by_model: vec!["Name".into()],
            typed: vec!["Ana".into()],
            names: vec!["name".into()],
        }
    }

    #[test]
    fn a_marked_message_is_found_with_what_the_model_wrote_and_what_was_typed() {
        let c = db();
        let conv = chat::create_conversation(&c, "t").unwrap();
        let holder = Id::new();
        let m = add_message(
            &c,
            conv.id,
            NewMessage::user_text("Name: Ana"),
            &mark(holder),
        )
        .unwrap();
        let plain = chat::add_message(&c, conv.id, NewMessage::user_text("hello")).unwrap();
        assert_eq!(get(&c, m.id).unwrap(), Some(mark(holder)));
        assert_eq!(get(&c, plain.id).unwrap(), None);
        let all = for_conversation(&c, conv.id).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[&m.id].typed, ["Ana"]);
    }

    #[test]
    fn a_block_is_used_once_and_a_second_send_stores_nothing() {
        let c = db();
        let conv = chat::create_conversation(&c, "t").unwrap();
        let holder = Id::new();
        add_message(&c, conv.id, NewMessage::user_text("a"), &mark(holder)).unwrap();
        assert!(already_sent(&c, holder, "call-1").unwrap());
        assert!(!already_sent(&c, holder, "call-2").unwrap());
        assert!(!already_sent(&c, Id::new(), "call-1").unwrap());
        assert!(add_message(&c, conv.id, NewMessage::user_text("b"), &mark(holder)).is_err());
        assert_eq!(chat::list_messages(&c, conv.id).unwrap().len(), 1);
        // The index is the backstop when a caller skips the check.
        let m = chat::add_message(&c, conv.id, NewMessage::user_text("c")).unwrap();
        let dup = c.execute(
            "INSERT INTO store_block_sends VALUES (?1, ?2, 'call-1', 'send_message', '[]', '[]', '[]')",
            params![m.id.to_string(), holder.to_string()],
        );
        assert!(dup.is_err());
    }

    fn used_block(c: &Connection) -> (Id, Id, StoredMessage) {
        let conv = chat::create_conversation(c, "t").unwrap().id;
        let holder = chat::add_message(c, conv, NewMessage::assistant_placeholder(None)).unwrap();
        let sent = add_message(
            c,
            conv,
            NewMessage::user_text("City: Oslo"),
            &mark(holder.id),
        )
        .unwrap();
        (conv, holder.id, sent)
    }

    fn stored(c: &Connection) -> (String, String, String) {
        c.query_row(
            "SELECT written_by_model, typed, names FROM store_block_sends",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    #[test]
    fn redacting_the_sent_message_clears_what_was_typed_and_keeps_the_block_locked() {
        let c = db();
        let (conv, holder, sent) = used_block(&c);
        assert_ne!(stored(&c).1, "[]");
        c.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [sent.id.to_string()],
        )
        .unwrap();
        assert_eq!(stored(&c), ("[]".into(), "[]".into(), "[]".into()));
        let all = for_conversation(&c, conv).unwrap();
        assert!(all[&sent.id].typed.is_empty() && all[&sent.id].names.is_empty());
        assert!(already_sent(&c, holder, "call-1").unwrap());
    }

    #[test]
    fn redacting_the_holder_clears_it_too() {
        let c = db();
        let (conv, holder, sent) = used_block(&c);
        c.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [holder.to_string()],
        )
        .unwrap();
        assert_eq!(stored(&c), ("[]".into(), "[]".into(), "[]".into()));
        assert!(
            for_conversation(&c, conv).unwrap()[&sent.id]
                .written_by_model
                .is_empty()
        );
        assert!(already_sent(&c, holder, "call-1").unwrap());
    }

    #[test]
    fn a_marker_row_that_was_never_cleared_is_still_read_as_empty_when_a_message_is_redacted() {
        let c = db();
        let (conv, _holder, sent) = used_block(&c);
        // A redaction that did not go through the trigger (the trigger is the only writer, so
        // take it away for this test) must not leak what is still in the row.
        c.execute_batch("DROP TRIGGER store_block_sends_redact")
            .unwrap();
        c.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [sent.id.to_string()],
        )
        .unwrap();
        assert_ne!(stored(&c).1, "[]");
        assert!(
            for_conversation(&c, conv).unwrap()[&sent.id]
                .typed
                .is_empty()
        );
    }

    #[test]
    fn the_loser_of_a_second_send_is_told_so_and_leaves_nothing() {
        let c = db();
        let (conv, holder, _sent) = used_block(&c);
        let before = chat::list_messages(&c, conv).unwrap().len();
        let e = add_message(&c, conv, NewMessage::user_text("again"), &mark(holder)).unwrap_err();
        assert!(
            matches!(e, StoreError::Invalid(ref m) if m == ALREADY_USED),
            "{e:?}"
        );
        assert_eq!(chat::list_messages(&c, conv).unwrap().len(), before);
    }

    fn shown_ids(c: &Connection, conv: Id) -> Vec<Id> {
        chat::list_messages(c, conv)
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect()
    }

    #[test]
    fn with_versions_on_a_send_goes_at_the_end_of_the_shown_path_and_a_used_block_stays_locked() {
        let c = db();
        chat::set_versions_on(&c, true).unwrap();
        let conv = chat::create_conversation(&c, "t").unwrap().id;
        let first = chat::add_message(&c, conv, NewMessage::user_text("one")).unwrap();
        let old_answer =
            chat::add_message(&c, conv, NewMessage::assistant_placeholder(None)).unwrap();
        // An answer that is still streaming blocks an edit, so finish these.
        c.execute("UPDATE store_messages SET status = 'complete'", [])
            .unwrap();
        // An edit makes a second version of the first message; its answer holds the block.
        let edited = chat::edit_message(&c, conv, first.id, NewMessage::user_text("two")).unwrap();
        let holder = chat::add_message(&c, conv, NewMessage::assistant_placeholder(None)).unwrap();
        c.execute("UPDATE store_messages SET status = 'complete'", [])
            .unwrap();
        let sent = add_message(
            &c,
            conv,
            NewMessage::user_text("City: Oslo"),
            &mark(holder.id),
        )
        .unwrap();
        assert_eq!(shown_ids(&c, conv), [edited.id, holder.id, sent.id]);
        let parent: Option<String> = c
            .query_row(
                "SELECT parent_id FROM store_messages WHERE id = ?1",
                [sent.id.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(parent, Some(holder.id.to_string()));

        // Showing the other version hides the block and its send; the block stays used.
        chat::choose_version(&c, conv, first.id).unwrap();
        assert_eq!(shown_ids(&c, conv), [first.id, old_answer.id]);
        assert!(already_sent(&c, holder.id, "call-1").unwrap());
        let again = add_message(&c, conv, NewMessage::user_text("again"), &mark(holder.id));
        assert!(matches!(again, Err(StoreError::Invalid(ref m)) if m == ALREADY_USED));
        assert_eq!(shown_ids(&c, conv), [first.id, old_answer.id]);

        // Back on the first one, the send is where it was, still marked.
        chat::choose_version(&c, conv, edited.id).unwrap();
        assert_eq!(shown_ids(&c, conv), [edited.id, holder.id, sent.id]);
        assert_eq!(get(&c, sent.id).unwrap(), Some(mark(holder.id)));
    }

    #[test]
    fn a_bad_handler_stores_nothing() {
        let c = db();
        let conv = chat::create_conversation(&c, "t").unwrap();
        let mut bad = mark(Id::new());
        bad.handler = "delete_everything".into();
        assert!(add_message(&c, conv.id, NewMessage::user_text("x"), &bad).is_err());
        assert!(chat::list_messages(&c, conv.id).unwrap().is_empty());
    }

    #[test]
    fn the_marker_goes_with_its_message() {
        let c = db();
        let conv = chat::create_conversation(&c, "t").unwrap();
        let m = add_message(&c, conv.id, NewMessage::user_text("x"), &mark(Id::new())).unwrap();
        c.execute(
            "DELETE FROM store_messages WHERE id = ?1",
            [m.id.to_string()],
        )
        .unwrap();
        assert!(for_conversation(&c, conv.id).unwrap().is_empty());
    }
}
