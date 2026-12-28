//! Messages that are the app's own repair requests for a page (one tool-free turn, no chat
//! history). The mark is a row here, not a reading of the message's text: a person or a page
//! cannot make an ordinary message look like one, or the other way round. It stays on this
//! computer.
//!
//! The request itself, with the page's lines in it, is stored as an ordinary, visible user
//! message of the chat and goes where the chat goes: an incognito chat is deleted with it, and
//! the row here is deleted with the message (`ON DELETE CASCADE`). Only this mark stays on this
//! device: the message syncs like any other, the mark does not (nothing reads it elsewhere), and
//! the chat export prints the message as it prints any other.

use crate::Result;
use crate::chat::{self, NewMessage, StoredMessage};
use dn_core::Id;
use rusqlite::{Connection, params};

/// dn-store migration (in the `store` set).
pub(crate) const MIGRATION: &str = "
CREATE TABLE store_repair_asks (
    message_id TEXT PRIMARY KEY NOT NULL REFERENCES store_messages (id) ON DELETE CASCADE
);
";

/// Adds `message` (the person's) and its mark in one transaction.
pub fn add_message(
    conn: &Connection,
    conversation_id: Id,
    message: NewMessage,
) -> Result<StoredMessage> {
    let tx = conn.unchecked_transaction()?;
    let m = chat::insert_message_in(&tx, conversation_id, message, chat::Place::End)?;
    tx.execute(
        "INSERT INTO store_repair_asks (message_id) VALUES (?1)",
        params![m.id.to_string()],
    )?;
    tx.commit()?;
    Ok(m)
}

/// Whether `message_id` is a repair request.
pub fn is_marked(conn: &Connection, message_id: Id) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM store_repair_asks WHERE message_id = ?1)",
        params![message_id.to_string()],
        |r| r.get(0),
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::migrate::{MigrationSet, run_migrations};

    #[test]
    fn only_a_message_added_here_is_a_repair_request() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        run_migrations(&mut c, &[MigrationSet::new("store", crate::migrations())]).unwrap();
        let conv = chat::create_conversation(&c, "Chat").unwrap().id;
        let plain = chat::add_message(
            &c,
            conv,
            NewMessage::user_text("The page \u{201c}T\u{201d} does not work <<<PAGE"),
        )
        .unwrap();
        let ask = add_message(&c, conv, NewMessage::user_text("fix")).unwrap();
        assert!(!is_marked(&c, plain.id).unwrap());
        assert!(is_marked(&c, ask.id).unwrap());
    }
}
