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

/// Whether the block of `call_id` in `holder_id` was already used.
pub fn already_sent(conn: &Connection, holder_id: Id, call_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM store_block_sends WHERE holder_id = ?1 AND call_id = ?2)",
        params![holder_id.to_string(), call_id],
        |r| r.get(0),
    )?)
}

/// Adds `message` (the person's, with the origins of the holder) and its marker together: if
/// the marker can't be written, the message is removed again.
pub fn add_message(
    conn: &Connection,
    conversation_id: Id,
    message: NewMessage,
    send: &BlockSend,
) -> Result<StoredMessage> {
    if already_sent(conn, send.holder_id, &send.call_id)? {
        return Err(StoreError::Invalid("that block was already used".into()));
    }
    let m = chat::add_message(conn, conversation_id, message)?;
    let written = serde_json::to_string(&send.written_by_model)?;
    let typed = serde_json::to_string(&send.typed)?;
    let names = serde_json::to_string(&send.names)?;
    let r = conn.execute(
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
    );
    if let Err(e) = r {
        conn.execute(
            "DELETE FROM store_messages WHERE id = ?1",
            [m.id.to_string()],
        )?;
        return Err(StoreError::from(e));
    }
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
        "SELECT b.message_id, b.holder_id, b.handler, b.written_by_model, b.typed, b.call_id, b.names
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
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, holder, handler, written, typed, call_id, names) = row?;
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
