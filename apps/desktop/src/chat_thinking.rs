//! The thinking level a person chose for a chat (#1548), kept like the chat's skill: one small
//! app table, no row = no choice (Auto: the reasoning policy decides). The default for new chats is
//! copied into a chat's row when the chat is made, so a later change of it touches no chat. The level is used
//! as it is: `ChatRequest::thinking` wins over the reasoning policy.

use crate::error::{IpcError, IpcResult};
use dn_core::Id;
use dn_core::chat::ThinkingLevel;
use dn_core::model::ModelRef;
use dn_store::{Connection, Result};
use rusqlite::{OptionalExtension, params};

/// App-owned table: the level each chat uses.
pub fn migrations() -> &'static [&'static str] {
    &["CREATE TABLE app_conversation_thinking (
        conversation_id TEXT    PRIMARY KEY NOT NULL,
        level           TEXT    NOT NULL,
        updated_at      INTEGER NOT NULL
    );"]
}

fn word(level: ThinkingLevel) -> &'static str {
    match level {
        ThinkingLevel::Off => "off",
        ThinkingLevel::Minimal => "minimal",
        ThinkingLevel::Low => "low",
        ThinkingLevel::Medium => "medium",
        ThinkingLevel::High => "high",
        ThinkingLevel::Max => "max",
    }
}

fn from_word(s: &str) -> Option<ThinkingLevel> {
    [
        ThinkingLevel::Off,
        ThinkingLevel::Minimal,
        ThinkingLevel::Low,
        ThinkingLevel::Medium,
        ThinkingLevel::High,
        ThinkingLevel::Max,
    ]
    .into_iter()
    .find(|l| word(*l) == s)
}

/// The level saved for a chat, if any. A stored word that isn't a level is an error, not "none":
/// it is never read as some other level.
pub fn chat_thinking(conn: &Connection, conversation_id: Id) -> Result<Option<ThinkingLevel>> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT level FROM app_conversation_thinking WHERE conversation_id = ?1",
            [conversation_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    match stored {
        None => Ok(None),
        Some(s) => from_word(&s).map(Some).ok_or_else(|| {
            dn_store::StoreError::Invalid(format!(
                "The thinking level saved for this chat, \"{s}\", isn't one the app knows."
            ))
        }),
    }
}

/// The error code of a saved level this version can't read (the person resets it to Auto).
pub const UNREADABLE: &str = "thinking_unreadable";

/// The chat's level for the screen and for a turn: a saved word that isn't a level is an error
/// that says how to get out (the picker's Auto), never read as another level.
pub fn read(conn: &Connection, conversation_id: Id) -> IpcResult<Option<ThinkingLevel>> {
    match chat_thinking(conn, conversation_id) {
        Err(dn_store::StoreError::Invalid(_)) => Err(IpcError::new(
            UNREADABLE,
            "The thinking level saved for this chat isn't one this version of Almend knows. Reset it to Auto.",
        )),
        other => Ok(other?),
    }
}

/// A level the model doesn't have is not saved for it: the choice is checked where it is made.
pub fn check_choice(model: Option<&ModelRef>, level: Option<ThinkingLevel>) -> IpcResult<()> {
    let Some(level) = level else {
        return Ok(());
    };
    let Some(model) = model else {
        return Err(IpcError::invalid(
            "Choose a model for this chat before choosing a thinking level.",
        ));
    };
    if crate::models::thinking_levels_of(model).contains(&level) {
        return Ok(());
    }
    Err(IpcError::invalid(format!(
        "{level:?} thinking isn't available for {model}."
    )))
}

/// The person's pick for a chat (`None` = Auto): the chat must exist, and the level must be one
/// the chat's model has (its own model, else the one the Chat slot would give it).
pub fn choose(
    state: &crate::state::AppState,
    conversation_id: Id,
    level: Option<ThinkingLevel>,
) -> IpcResult<()> {
    // The model is read first: `chat_model` takes the database itself.
    dn_store::chat::get_conversation(&*state.db()?, conversation_id)?;
    let model = crate::chat::chat_model(state, conversation_id)?
        .or_else(|| state.settings().ok().and_then(|s| s.slot("chat")));
    check_choice(model.as_ref(), level)?;
    Ok(set_chat_thinking(&*state.db()?, conversation_id, level)?)
}

/// Forgets the chat's level when `model` doesn't have it, and returns it so the screen can say so.
/// A level that can't be read is left for [`read`] to refuse.
pub fn drop_unlisted(
    conn: &Connection,
    conversation_id: Id,
    model: &ModelRef,
) -> IpcResult<Option<ThinkingLevel>> {
    let Ok(Some(level)) = chat_thinking(conn, conversation_id) else {
        return Ok(None);
    };
    if crate::models::thinking_levels_of(model).contains(&level) {
        return Ok(None);
    }
    set_chat_thinking(conn, conversation_id, None)?;
    Ok(Some(level))
}

/// Saves (or, with `None`, clears) the level for a chat.
pub fn set_chat_thinking(
    conn: &Connection,
    conversation_id: Id,
    level: Option<ThinkingLevel>,
) -> Result<()> {
    match level {
        Some(l) => conn.execute(
            "INSERT INTO app_conversation_thinking (conversation_id, level, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(conversation_id) DO UPDATE SET level = ?2, updated_at = ?3",
            params![conversation_id.to_string(), word(l), dn_store::now_ms()],
        )?,
        None => conn.execute(
            "DELETE FROM app_conversation_thinking WHERE conversation_id = ?1",
            [conversation_id.to_string()],
        )?,
    };
    Ok(())
}

/// Forgets a chat's level (the chat was deleted).
pub fn forget_chat(conn: &Connection, conversation_id: Id) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM app_conversation_thinking WHERE conversation_id = ?1",
        [conversation_id.to_string()],
    )?)
}

pub fn delete_all(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM app_conversation_thinking", [])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        dn_store::open_in_memory(&crate::state::migration_sets()).unwrap()
    }

    #[test]
    fn a_chat_keeps_its_own_level_until_it_is_cleared() {
        let db = conn();
        let a = Id::new();
        let b = Id::new();
        assert_eq!(chat_thinking(&db, a).unwrap(), None);
        set_chat_thinking(&db, a, Some(ThinkingLevel::High)).unwrap();
        set_chat_thinking(&db, a, Some(ThinkingLevel::Low)).unwrap();
        assert_eq!(chat_thinking(&db, a).unwrap(), Some(ThinkingLevel::Low));
        assert_eq!(chat_thinking(&db, b).unwrap(), None);
        set_chat_thinking(&db, a, None).unwrap();
        assert_eq!(chat_thinking(&db, a).unwrap(), None);
    }

    #[test]
    fn every_level_round_trips() {
        let db = conn();
        let a = Id::new();
        for l in [
            ThinkingLevel::Off,
            ThinkingLevel::Minimal,
            ThinkingLevel::Low,
            ThinkingLevel::Medium,
            ThinkingLevel::High,
            ThinkingLevel::Max,
        ] {
            set_chat_thinking(&db, a, Some(l)).unwrap();
            assert_eq!(chat_thinking(&db, a).unwrap(), Some(l));
            // The words are the ones dn-core writes.
            assert_eq!(serde_json::to_value(l).unwrap(), word(l));
        }
    }

    #[test]
    fn a_word_that_is_not_a_level_is_an_error_not_a_level() {
        let db = conn();
        let a = Id::new();
        db.execute(
            "INSERT INTO app_conversation_thinking VALUES (?1, 'turbo', 0)",
            [a.to_string()],
        )
        .unwrap();
        assert!(chat_thinking(&db, a).is_err());
    }

    #[test]
    fn deleting_a_chat_or_everything_forgets_the_level() {
        let db = conn();
        let a = Id::new();
        let b = Id::new();
        set_chat_thinking(&db, a, Some(ThinkingLevel::High)).unwrap();
        set_chat_thinking(&db, b, Some(ThinkingLevel::High)).unwrap();
        assert_eq!(forget_chat(&db, a).unwrap(), 1);
        assert_eq!(chat_thinking(&db, a).unwrap(), None);
        assert_eq!(chat_thinking(&db, b).unwrap(), Some(ThinkingLevel::High));
        delete_all(&db).unwrap();
        assert_eq!(chat_thinking(&db, b).unwrap(), None);
    }
}
