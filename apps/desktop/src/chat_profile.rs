//! The core profile in a chat (ADR-0020 §4.1, #346, #511): what the person said or confirmed
//! about themselves, in the prompt's stable prefix, frozen per conversation so a new memory
//! doesn't change the cached prefix.
//!
//! - **Built** with [`dn_memory::read::profile_with`]: active, confirmed items only (never
//!   pending ones, never someone else's claims), whole items, within the chat policy's cap.
//! - **Frozen:** the next turns reuse it as long as every item in it is unchanged and the
//!   chat's model is as local as before. It's built again when one of its items is edited,
//!   removed or no longer active, after a compaction (the prefix changes anyway), or when the
//!   model's locality changes.
//! - **Never** in an incognito chat, or with memory off.
//! - **Source check (ADR-0046 §4.2):** a memory whose source changed or went (an edit,
//!   Regenerate, a redaction) isn't in the profile, and a frozen profile holding one is built
//!   again, until the person keeps or deletes it. A frozen profile keeps a stamp of the chats
//!   its items came from and checks again only when one of them changed; each chat is read
//!   once per check, without its content.
//! - **Origins (ADR-0022):** an item whose origin needs consent to go to a cloud model, and
//!   doesn't have it, isn't in the profile for a cloud model. The profile's origins join the
//!   run's, so the answer is stored with them, and removing an origin removes the frozen
//!   copy ([`remove_by_origin`]).

use dn_core::Id;
use dn_core::origin::{Locality, Origins, Removal};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

pub fn migrations() -> &'static [&'static str] {
    &[
        "CREATE TABLE app_chat_profile (
        conversation_id TEXT    PRIMARY KEY NOT NULL,
        text            TEXT    NOT NULL,
        labels          TEXT    NOT NULL,
        items           TEXT    NOT NULL,
        origins         TEXT,
        locality        TEXT    NOT NULL,
        updated_at      INTEGER NOT NULL
    )",
        // The stamps of the chats its items came from, as [[conversation id, stamp]]: a frozen
        // profile checks its sources again only when one moved (ADR-0046 §4.2). NULL in a profile
        // frozen before; it's built again.
        "ALTER TABLE app_chat_profile ADD COLUMN sources TEXT",
    ]
}

/// A chat's frozen profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Frozen {
    pub text: String,
    /// `M<n>` → item id, in profile order (for citations).
    pub labels: Vec<(String, String)>,
    pub origins: Origins,
}

/// What an item looked like when it was frozen: any change to what the model reads, or to
/// whether it may be read, gives another fingerprint.
fn fingerprint(i: &dn_memory::Item) -> String {
    let fields = serde_json::json!([
        i.scope,
        i.kind,
        i.subject,
        i.text,
        i.status,
        i.trust,
        i.third_party,
        i.valid_to,
        i.origins,
    ]);
    hex(&Sha256::digest(fields.to_string().as_bytes()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn locality_name(l: Locality) -> &'static str {
    match l {
        Locality::OnDevice => "on_device",
        Locality::LocalNetwork => "local_network",
        Locality::Cloud => "cloud",
    }
}

type Error = Box<dyn std::error::Error + Send + Sync>;

/// The chat's profile for this turn: the frozen one while it still holds, or a new one,
/// frozen. `None` in an incognito chat, with memory off, or when nothing qualifies.
pub fn for_turn(
    db: &Connection,
    conversation: &dn_store::chat::Conversation,
    settings: &crate::settings::Settings,
    locality: Locality,
) -> Result<Option<Frozen>, Error> {
    if conversation.incognito {
        forget_chat(db, conversation.id)?;
        return Ok(None);
    }
    let project = conversation.project_id.map(|p| p.to_string());
    let scopes = dn_memory::read_scopes(db, project.as_deref())?;
    if scopes.is_empty() {
        forget_chat(db, conversation.id)?;
        return Ok(None);
    }
    let mut messages = crate::memory::Messages::new(db);
    if let Some(f) = frozen(
        db,
        &mut messages,
        conversation.id,
        locality,
        &scopes,
        settings,
    )? {
        return Ok(Some(f));
    }
    let flagged = flagged(db, &mut messages, &scopes, |i| {
        i.trust >= dn_memory::Trust::UserConfirmed && !i.third_party
    })?;
    let keep = |i: &dn_memory::Item| {
        crate::origins::missing_consent(settings, &i.origins, locality).is_none()
            && !flagged.contains(&i.id)
    };
    let built = dn_memory::read::profile_with(
        db,
        &scopes,
        dn_runtime::Policy::chat().profile_cap(),
        dn_runtime::estimate::units,
        keep,
    )?;
    let Some(p) = built else {
        forget_chat(db, conversation.id)?;
        return Ok(None);
    };
    let mut items = Vec::new();
    let mut chats: Vec<Id> = Vec::new();
    for (_, id) in &p.labels {
        if let Some(d) = dn_memory::detail(db, id)? {
            items.push((id.clone(), fingerprint(&d.item)));
            for c in messages.chats_of(&d.sources)? {
                if !chats.contains(&c) {
                    chats.push(c);
                }
            }
        }
    }
    let mut stamps = Vec::new();
    for c in chats {
        stamps.push((c.to_string(), messages.stamp(c)?));
    }
    db.execute(
        "INSERT INTO app_chat_profile
             (conversation_id, text, labels, items, origins, locality, updated_at, sources)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (conversation_id) DO UPDATE SET
             text = excluded.text, labels = excluded.labels, items = excluded.items,
             origins = excluded.origins, locality = excluded.locality,
             updated_at = excluded.updated_at, sources = excluded.sources",
        params![
            conversation.id.to_string(),
            p.text,
            serde_json::to_string(&p.labels)?,
            serde_json::to_string(&items)?,
            p.origins.to_json(),
            locality_name(locality),
            dn_store::now_ms(),
            serde_json::to_string(&stamps)?,
        ],
    )?;
    Ok(Some(Frozen {
        text: p.text,
        labels: p.labels,
        origins: p.origins,
    }))
}

/// The frozen profile, if every item in it is unchanged, the chats they came from show what
/// they showed then (else their sources are checked again on the rebuild), and it was built
/// for `locality`.
/// Every item must still be in a scope the chat may read now (a moved chat, a moved memory,
/// "Use account memory" turned off), and its origins must still be allowed to go to the
/// model (consent can be taken back).
fn frozen(
    db: &Connection,
    messages: &mut crate::memory::Messages<'_>,
    conversation_id: Id,
    locality: Locality,
    scopes: &[dn_memory::Scope],
    settings: &crate::settings::Settings,
) -> Result<Option<Frozen>, Error> {
    type Row = (
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
    );
    let row: Option<Row> = db
        .query_row(
            "SELECT text, labels, items, origins, locality, sources FROM app_chat_profile
             WHERE conversation_id = ?1",
            [conversation_id.to_string()],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?;
    let Some((text, labels, items, origins, built_for, Some(sources))) = row else {
        return Ok(None);
    };
    if built_for != locality_name(locality) {
        return Ok(None);
    }
    let items: Vec<(String, String)> = serde_json::from_str(&items)?;
    for (id, fp) in &items {
        match dn_memory::get(db, id)? {
            Some(i)
                if i.status == dn_memory::Status::Active
                    && i.valid_to.is_none()
                    && scopes.contains(&i.scope)
                    && crate::origins::missing_consent(settings, &i.origins, locality)
                        .is_none()
                    && fingerprint(&i) == *fp => {}
            _ => return Ok(None),
        }
    }
    let stamps: Vec<(String, String)> = serde_json::from_str(&sources)?;
    for (c, stamp) in &stamps {
        let Some(c) = crate::memory::parse_id(c) else {
            return Ok(None);
        };
        if messages.stamp(c)? != *stamp {
            return Ok(None);
        }
    }
    Ok(Some(Frozen {
        text,
        labels: serde_json::from_str(&labels)?,
        origins: Origins::from_json(origins.as_deref())?,
    }))
}

/// The active items in `scopes` that `candidate` takes whose source changed or went: the
/// profile's candidates, or every item for `recall`.
pub(crate) fn flagged(
    db: &Connection,
    messages: &mut crate::memory::Messages<'_>,
    scopes: &[dn_memory::Scope],
    candidate: impl Fn(&dn_memory::Item) -> bool,
) -> Result<std::collections::HashSet<String>, Error> {
    let mut out = std::collections::HashSet::new();
    for scope in scopes {
        let items = dn_memory::list(
            db,
            &dn_memory::Filter {
                status: Some(dn_memory::Status::Active),
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )?;
        for i in items {
            if !candidate(&i) {
                continue;
            }
            let sources = dn_memory::detail(db, &i.id)?
                .map(|d| d.sources)
                .unwrap_or_default();
            if messages.check(&sources)? != dn_memory::SourceCheck::Found {
                out.insert(i.id);
            }
        }
    }
    Ok(out)
}

/// Forgets the chat's frozen profile: the next turn builds it again (after a compaction, or
/// when the chat is deleted).
pub fn forget_chat(db: &Connection, conversation_id: Id) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM app_chat_profile WHERE conversation_id = ?1",
        [conversation_id.to_string()],
    )?;
    Ok(())
}

/// Forgets every frozen profile that holds `item_id`, at once, so an edited or deleted
/// memory's old text doesn't stay in a copy until that chat's next turn.
pub fn forget_item(db: &Connection, item_id: &str) -> rusqlite::Result<usize> {
    db.execute(
        "DELETE FROM app_chat_profile WHERE EXISTS
             (SELECT 1 FROM json_each(app_chat_profile.labels) j
              WHERE json_extract(j.value, '$[1]') = ?1)",
        [item_id],
    )
}

/// [`dn_memory::forget`] (a deleted chat, or one source), and every frozen profile that held
/// an item it removed, in the same call: a deleted memory's text doesn't stay in another
/// chat's copy (ADR-0020 §4.1). Returns the removed ids.
pub fn forget_memory(db: &Connection, what: dn_memory::Forget<'_>) -> Result<Vec<String>, Error> {
    let ids = dn_memory::forget(db, what)?;
    for id in &ids {
        forget_item(db, id)?;
    }
    Ok(ids)
}

/// [`dn_memory::delete`] (the person deletes a memory), and every frozen copy of it.
pub fn delete_memory(db: &Connection, id: &str) -> Result<dn_memory::Deleted, Error> {
    let d = dn_memory::delete(db, id)?;
    forget_item(db, id)?;
    Ok(d)
}

/// Forgets every frozen profile ("Delete all local data").
pub fn delete_all(db: &Connection) -> rusqlite::Result<()> {
    db.execute("DELETE FROM app_chat_profile", [])?;
    Ok(())
}

/// ADR-0022 removal: a frozen profile that holds content of the removed origin goes whole;
/// the next turn builds it from what's left. For the retention runner.
pub fn remove_by_origin(db: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let origin = removal.origin().as_str();
    let (field, op, bound) = match removal {
        Removal::Expire { before_ms, .. } => ("first_at_ms", "<=", *before_ms),
        Removal::Revoke {
            up_to_generation, ..
        } => ("generation", "<=", i64::from(*up_to_generation)),
    };
    db.execute(
        &format!(
            "DELETE FROM app_chat_profile WHERE origins IS NOT NULL AND EXISTS
                 (SELECT 1 FROM json_each(app_chat_profile.origins)
                  WHERE key = ?1 AND json_extract(value, '$.{field}') {op} ?2)"
        ),
        params![origin, bound],
    )
}

/// The origins in frozen profiles, with their oldest time, for the retention sweep.
pub fn origins_present(
    db: &Connection,
) -> rusqlite::Result<Vec<(dn_core::origin::OriginId, dn_core::origin::Stamp)>> {
    let mut stmt = db.prepare(
        "SELECT j.key, min(json_extract(j.value, '$.first_at_ms')),
                min(json_extract(j.value, '$.generation'))
         FROM app_chat_profile p, json_each(p.origins) j
         WHERE p.origins IS NOT NULL GROUP BY j.key",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, first_at_ms, generation) = row?;
        let id = dn_core::origin::OriginId::new(&id).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })?;
        out.push((
            id,
            dn_core::origin::Stamp {
                generation: u32::try_from(generation).unwrap_or(u32::MAX),
                first_at_ms,
            },
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::AppState;
    use dn_memory::{Kind, Scope};

    fn setup() -> (AppState, dn_store::chat::Conversation) {
        let st = AppState::in_memory().unwrap();
        let c = st.create_conversation().unwrap();
        (st, c)
    }

    fn remember(db: &Connection, text: &str) -> dn_memory::Item {
        dn_memory::add_user(db, Scope::Account, Kind::Preference, "answers", text, None).unwrap()
    }

    fn turn(db: &Connection, c: &dn_store::chat::Conversation, l: Locality) -> Option<Frozen> {
        let s = crate::settings::load(db).unwrap();
        for_turn(db, c, &s, l).unwrap()
    }

    #[test]
    fn it_is_frozen_until_one_of_its_items_changes() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let short = remember(&db, "Prefers short answers.");
        let first = turn(&db, &c, Locality::OnDevice).expect("a profile");
        assert!(
            first
                .text
                .contains("[M1] (preference, answers) Prefers short answers.")
        );
        // A new memory doesn't change the frozen profile (the cached prefix holds).
        remember(&db, "Writes in British English.");
        assert_eq!(turn(&db, &c, Locality::OnDevice).unwrap(), first);
        // Editing an item in it rebuilds it, with the new item too.
        dn_memory::edit(
            &db,
            &short.id,
            dn_memory::Edit {
                text: "Prefers very short answers.".into(),
                kind: Kind::Preference,
                subject: "answers".into(),
                scope: Scope::Account,
            },
        )
        .unwrap();
        let next = turn(&db, &c, Locality::OnDevice).unwrap();
        assert!(next.text.contains("Prefers very short answers."));
        assert!(next.text.contains("British English"));
        // Deleting one rebuilds it without it.
        dn_memory::delete(&db, &short.id).unwrap();
        let after = turn(&db, &c, Locality::OnDevice).unwrap();
        assert!(!after.text.contains("short answers"));
    }

    #[test]
    fn never_in_incognito_with_memory_off_or_from_pending_items() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        remember(&db, "Prefers short answers.");
        let inc = dn_store::chat::create_conversation_with(&db, "i", None, true).unwrap();
        assert_eq!(turn(&db, &inc, Locality::OnDevice), None);
        let n: i64 = db
            .query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0, "nothing kept for an incognito chat");

        // A pending suggestion never goes in.
        dn_memory::suggest(
            &db,
            dn_memory::Suggestion {
                scope: Scope::Account,
                kind: Kind::Fact,
                subject: "home".into(),
                text: "Lives in Lisbon.".into(),
                third_party: false,
                created_by: "model:test@1".into(),
                sources: vec![dn_memory::Source {
                    kind: dn_memory::SourceKind::Message,
                    ref_id: "m1".into(),
                    conversation_id: Some(c.id.to_string()),
                    title: "t".into(),
                    at: 1,
                    quote: None,
                }],
                origins: Origins::new(),
            },
        )
        .unwrap();
        let p = turn(&db, &c, Locality::OnDevice).unwrap();
        assert!(!p.text.contains("Lisbon"));

        dn_memory::set_settings(
            &db,
            &Scope::Account,
            dn_memory::Settings {
                enabled: false,
                remember_automatically: false,
                use_account: true,
            },
        )
        .unwrap();
        assert_eq!(turn(&db, &c, Locality::OnDevice), None);
    }

    #[test]
    fn content_that_needs_consent_stays_off_a_cloud_model_and_goes_with_its_origin() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let mail = dn_core::origin::OriginId::mcp("gmail").unwrap();
        let tag = Origins::one(
            mail.clone(),
            dn_store::retention::stamp(&db, &mail).unwrap(),
        );
        let it = remember(&db, "Flies to Porto on Friday.");
        db.execute(
            "UPDATE memory_items SET origins = ?2 WHERE id = ?1",
            params![it.id, tag.to_json()],
        )
        .unwrap();
        remember(&db, "Prefers short answers.");
        let mut s = crate::settings::load(&db).unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        crate::settings::save(&db, &s).unwrap();

        // A cloud model without consent: left out. On this device: in, with its origin.
        let cloud = turn(&db, &c, Locality::Cloud).unwrap();
        assert!(!cloud.text.contains("Porto"));
        assert!(cloud.origins.is_empty());
        let local = turn(&db, &c, Locality::OnDevice).unwrap();
        assert!(
            local.text.contains("Porto"),
            "rebuilt for the other locality"
        );
        assert_eq!(local.origins, tag);
        assert!(
            origins_present(&db)
                .unwrap()
                .iter()
                .any(|(o, _)| *o == mail)
        );

        // Revoking the origin removes the frozen copy.
        let removal = Removal::Revoke {
            origin: mail,
            up_to_generation: 1,
        };
        assert_eq!(remove_by_origin(&db, &removal).unwrap(), 1);
        let n: i64 = db
            .query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn a_moved_chat_or_memory_doesnt_keep_memories_it_may_not_read() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let a = dn_store::project::create_project(&db, "A").unwrap();
        let b = dn_store::project::create_project(&db, "B").unwrap();
        let secret = dn_memory::add_user(
            &db,
            Scope::Project(a.id.to_string()),
            Kind::Fact,
            "client",
            "Client A's budget is 2M.",
            None,
        )
        .unwrap();
        let has = |c: &dn_store::chat::Conversation| {
            turn(&db, c, Locality::OnDevice).is_some_and(|p| p.text.contains("2M"))
        };
        let in_project = |p: Option<Id>| {
            dn_store::chat::set_conversation_project(&db, c.id, p).unwrap();
            dn_store::chat::get_conversation(&db, c.id).unwrap()
        };
        assert!(has(&in_project(Some(a.id))));
        // The chat moves to project B: project A's memory doesn't go with it.
        assert!(!has(&in_project(Some(b.id))));
        // Back in A, then the memory moves to B with the same words: A's chat drops it.
        let back = in_project(Some(a.id));
        assert!(has(&back));
        dn_memory::edit(
            &db,
            &secret.id,
            dn_memory::Edit {
                text: "Client A's budget is 2M.".into(),
                kind: Kind::Fact,
                subject: "client".into(),
                scope: Scope::Project(b.id.to_string()),
            },
        )
        .unwrap();
        assert!(!has(&back));
    }

    #[test]
    fn consent_taken_back_drops_the_item_from_a_frozen_profile() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let mail = dn_core::origin::OriginId::mcp("gmail").unwrap();
        let tag = Origins::one(
            mail.clone(),
            dn_store::retention::stamp(&db, &mail).unwrap(),
        );
        let it = remember(&db, "Flies to Porto on Friday.");
        db.execute(
            "UPDATE memory_items SET origins = ?2 WHERE id = ?1",
            params![it.id, tag.to_json()],
        )
        .unwrap();
        let mut s = crate::settings::load(&db).unwrap();
        s.data_rules
            .insert("mcp:gmail".into(), "provider_mail".into());
        s.cloud_consent.insert("mcp:gmail".into());
        crate::settings::save(&db, &s).unwrap();
        assert!(
            turn(&db, &c, Locality::Cloud)
                .unwrap()
                .text
                .contains("Porto")
        );
        s.cloud_consent.clear();
        crate::settings::save(&db, &s).unwrap();
        assert!(turn(&db, &c, Locality::Cloud).is_none_or(|p| !p.text.contains("Porto")));
    }

    /// A kept memory from what the person said in chat `c`, with its quote.
    fn from_chat(
        db: &Connection,
        c: &dn_store::chat::Conversation,
        said: &str,
        quote: &str,
        text: &str,
    ) -> (dn_memory::Item, dn_store::chat::StoredMessage) {
        let m = dn_store::chat::add_message(db, c.id, dn_store::chat::NewMessage::user_text(said))
            .unwrap();
        (kept_from(db, c, &m, quote, text), m)
    }

    /// A kept memory whose quoted source is message `m` of chat `c`.
    fn kept_from(
        db: &Connection,
        c: &dn_store::chat::Conversation,
        m: &dn_store::chat::StoredMessage,
        quote: &str,
        text: &str,
    ) -> dn_memory::Item {
        let said = m.text();
        let start = said.find(quote).unwrap();
        let it = dn_memory::suggest(
            db,
            dn_memory::Suggestion {
                scope: Scope::Account,
                kind: Kind::Fact,
                subject: "home".into(),
                text: text.into(),
                third_party: false,
                created_by: "model:test@1".into(),
                sources: vec![dn_memory::Source {
                    kind: dn_memory::SourceKind::Message,
                    ref_id: m.id.to_string(),
                    conversation_id: Some(c.id.to_string()),
                    title: "x".into(),
                    at: 1,
                    quote: Some(dn_memory::Quote {
                        text: quote.into(),
                        start: start as u32,
                        end: (start + quote.len()) as u32,
                    }),
                }],
                origins: Origins::new(),
            },
        )
        .unwrap();
        dn_memory::keep(db, &it.id).unwrap();
        it
    }

    fn has(db: &Connection, c: &dn_store::chat::Conversation, words: &str) -> bool {
        turn(db, c, Locality::OnDevice).is_some_and(|p| p.text.contains(words))
    }

    fn answer(
        db: &Connection,
        c: &dn_store::chat::Conversation,
        text: &str,
    ) -> dn_store::chat::StoredMessage {
        let a = dn_store::chat::add_message(
            db,
            c.id,
            dn_store::chat::NewMessage::assistant_placeholder(None),
        )
        .unwrap();
        dn_store::chat::finish_message(
            db,
            a.id,
            dn_store::chat::MessageOutcome {
                content: vec![dn_core::chat::ContentPart::Text { text: text.into() }],
                tool_calls: vec![],
                status: dn_store::chat::MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![],
                search_suggestions: None,
            },
        )
        .unwrap();
        dn_store::chat::get_message(db, a.id).unwrap()
    }

    fn stamps(db: &Connection, c: &dn_store::chat::Conversation) -> Option<String> {
        db.query_row(
            "SELECT sources FROM app_chat_profile WHERE conversation_id = ?1",
            [c.id.to_string()],
            |r| r.get(0),
        )
        .unwrap()
    }

    #[test]
    fn a_frozen_profile_is_reused_while_its_source_chats_dont_move() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        assert!(has(&db, &c, "Lisbon"));
        let before = stamps(&db, &c).unwrap();
        assert!(before.contains(&c.id.to_string()), "{before}");
        // A new memory doesn't change it: the stamps match, so it's reused as it was.
        remember(&db, "Prefers short answers.");
        assert!(!has(&db, &c, "short answers"));
        assert_eq!(stamps(&db, &c).unwrap(), before);
        // A new message in the source chat moves its stamp: checked again and built again.
        dn_store::chat::add_message(&db, c.id, dn_store::chat::NewMessage::user_text("Hi."))
            .unwrap();
        assert!(has(&db, &c, "short answers"));
        assert_ne!(stamps(&db, &c).unwrap(), before);
    }

    #[test]
    fn a_profile_frozen_before_stamps_upgrades_and_is_built_again() {
        // A database with only the first migration, and a frozen profile in it.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(migrations()[0]).unwrap();
        conn.execute(
            "INSERT INTO app_chat_profile (conversation_id, text, labels, items, origins, locality, updated_at)
             VALUES ('c', 'old', '[]', '[]', NULL, 'on_device', 1)",
            [],
        )
        .unwrap();
        conn.execute_batch(migrations()[1]).unwrap();
        let sources: Option<String> = conn
            .query_row("SELECT sources FROM app_chat_profile", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sources, None);
        // Such a row isn't reused: the next turn builds the profile again, with stamps.
        let (st, c) = setup();
        let db = st.db().unwrap();
        from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        assert!(has(&db, &c, "Lisbon"));
        db.execute("UPDATE app_chat_profile SET sources = NULL", [])
            .unwrap();
        remember(&db, "Prefers short answers.");
        assert!(has(&db, &c, "short answers"), "built again");
        assert!(stamps(&db, &c).is_some());
    }

    #[test]
    fn with_versions_on_an_edit_hides_the_source_and_switching_back_shows_it() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        dn_store::chat::set_versions_on(&db, true).unwrap();
        let (_, m) = from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        remember(&db, "Prefers short answers.");
        assert!(has(&db, &c, "Lisbon"));
        // Edit: the old message is kept as a version behind the arrows, but not shown.
        let new = dn_store::chat::edit_message(
            &db,
            c.id,
            m.id,
            dn_store::chat::NewMessage::user_text("I live in Porto."),
        )
        .unwrap();
        assert!(
            !has(&db, &c, "Lisbon"),
            "the frozen copy is built again without it"
        );
        // Switching back to the version that says it: found again.
        dn_store::chat::choose_version(&db, c.id, m.id).unwrap();
        forget_chat(&db, c.id).unwrap();
        assert!(has(&db, &c, "Lisbon"));
        // And away again: the frozen copy that held it goes.
        dn_store::chat::choose_version(&db, c.id, new.id).unwrap();
        assert!(!has(&db, &c, "Lisbon"));
    }

    #[test]
    fn with_versions_on_retry_hides_the_answer_a_memory_came_from() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        dn_store::chat::set_versions_on(&db, true).unwrap();
        dn_store::chat::add_message(
            &db,
            c.id,
            dn_store::chat::NewMessage::user_text("Where do I live?"),
        )
        .unwrap();
        let a = answer(&db, &c, "You live in Lisbon.");
        kept_from(&db, &c, &a, "You live in Lisbon", "Lives in Lisbon.");
        remember(&db, "Prefers short answers.");
        assert!(has(&db, &c, "Lisbon"));
        dn_store::chat::edit_message(
            &db,
            c.id,
            a.id,
            dn_store::chat::NewMessage::assistant_placeholder(None),
        )
        .unwrap();
        assert!(!has(&db, &c, "Lisbon"));
    }

    #[test]
    fn a_synced_delete_or_a_redacted_block_send_flags_the_memory() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let (_, m) = from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        remember(&db, "Prefers short answers.");
        assert!(has(&db, &c, "Lisbon"));
        dn_store::sync_rows::delete_message(&db, &m.id.to_string()).unwrap();
        assert!(!has(&db, &c, "Lisbon"));
        // A message sent from an inline block, redacted later (the block_send trigger clears
        // what was typed): Source changed.
        let holder = answer(&db, &c, "Pick one.");
        let sent = dn_store::block_send::add_message(
            &db,
            c.id,
            dn_store::chat::NewMessage::user_text("I work in Porto."),
            &dn_store::block_send::BlockSend {
                holder_id: holder.id,
                call_id: "call-1".into(),
                handler: "send_message".into(),
                written_by_model: vec![],
                typed: vec![],
                names: vec![],
            },
        )
        .unwrap();
        kept_from(&db, &c, &sent, "I work in Porto", "Works in Porto.");
        forget_chat(&db, c.id).unwrap();
        assert!(has(&db, &c, "Porto"));
        db.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [sent.id.to_string()],
        )
        .unwrap();
        assert!(!has(&db, &c, "Porto"));
    }

    #[test]
    fn deleting_one_chat_keeps_a_memory_another_chat_still_supports() {
        let (st, y) = setup();
        let x = st.create_conversation().unwrap();
        let db = st.db().unwrap();
        let (it, _) = from_chat(
            &db,
            &x,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        let other = dn_store::chat::add_message(
            &db,
            y.id,
            dn_store::chat::NewMessage::user_text("Lisbon is home."),
        )
        .unwrap();
        db.execute(
            "INSERT INTO memory_sources (item_id, kind, ref_id, conversation_id, title, at) VALUES (?1, 'message', ?2, ?3, 'y', 1)",
            rusqlite::params![it.id, other.id.to_string(), y.id.to_string()],
        )
        .unwrap();
        remember(&db, "Prefers short answers.");
        let gone = forget_memory(&db, dn_memory::Forget::Conversation(&x.id.to_string())).unwrap();
        assert!(gone.is_empty(), "it has another source");
        // The quoted source went with its chat; the other message still holds it up.
        assert!(has(&db, &y, "Lisbon"));
    }

    #[test]
    fn keep_is_refused_while_the_words_are_still_there() {
        let (st, c) = setup();
        let (it, m) = {
            let db = st.db().unwrap();
            from_chat(
                &db,
                &c,
                "I live in Lisbon.",
                "I live in Lisbon",
                "Lives in Lisbon.",
            )
        };
        assert!(crate::memory::keep_source(&st, &it.id).is_err());
        {
            let db = st.db().unwrap();
            dn_store::chat::truncate_from(&db, c.id, m.id).unwrap();
        }
        assert!(crate::memory::keep_source(&st, &it.id).is_ok());
    }

    #[test]
    fn a_memory_whose_message_regenerate_removed_leaves_the_profile_until_kept() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let (it, m) = from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        remember(&db, "Prefers short answers.");
        assert!(
            turn(&db, &c, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );
        // Regenerate or an edit removes the message: the frozen copy is built again
        // without it, and it stays out of new profiles.
        dn_store::chat::truncate_from(&db, c.id, m.id).unwrap();
        let after = turn(&db, &c, Locality::OnDevice).unwrap();
        assert!(!after.text.contains("Lisbon"));
        assert!(after.text.contains("short answers"));
        // Not deleted: the person decides.
        assert_eq!(
            dn_memory::get(&db, &it.id).unwrap().unwrap().status,
            dn_memory::Status::Active
        );
        // Kept: used again.
        let mut messages = crate::memory::Messages::new(&db);
        dn_memory::keep_source(&db, &it.id, |r| messages.now(r)).unwrap();
        forget_chat(&db, c.id).unwrap();
        assert!(
            turn(&db, &c, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );
    }

    #[test]
    fn a_memory_whose_message_no_longer_has_the_words_leaves_the_profile() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let (_, m) = from_chat(
            &db,
            &c,
            "I live in Lisbon.",
            "I live in Lisbon",
            "Lives in Lisbon.",
        );
        remember(&db, "Prefers short answers.");
        assert!(
            turn(&db, &c, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );
        // Redacted (ADR-0022): the words are gone from the message.
        db.execute(
            "UPDATE store_messages SET redacted_at = 5 WHERE id = ?1",
            [m.id.to_string()],
        )
        .unwrap();
        assert!(
            !turn(&db, &c, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );
    }

    #[test]
    fn a_memory_forgotten_with_its_chat_leaves_no_copy_in_another_chats_profile() {
        let (st, y) = setup();
        // Made before the lock is taken: `create_conversation` takes it too.
        let x = st.create_conversation().unwrap();
        let db = st.db().unwrap();
        let said = dn_store::chat::add_message(
            &db,
            x.id,
            dn_store::chat::NewMessage::user_text("I live in Lisbon."),
        )
        .unwrap();
        // A memory whose only source is chat X, kept by the person.
        let it = dn_memory::suggest(
            &db,
            dn_memory::Suggestion {
                scope: Scope::Account,
                kind: Kind::Fact,
                subject: "home".into(),
                text: "Lives in Lisbon.".into(),
                third_party: false,
                created_by: "model:test@1".into(),
                sources: vec![dn_memory::Source {
                    kind: dn_memory::SourceKind::Message,
                    ref_id: said.id.to_string(),
                    conversation_id: Some(x.id.to_string()),
                    title: "x".into(),
                    at: 1,
                    quote: None,
                }],
                origins: Origins::new(),
            },
        )
        .unwrap();
        dn_memory::keep(&db, &it.id).unwrap();
        let other = remember(&db, "Prefers short answers.");
        assert!(
            turn(&db, &y, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );
        let rows = |db: &Connection| -> i64 {
            db.query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(rows(&db), 1);

        // Chat X goes: its memory goes, and Y's copy with it, at once.
        let gone = forget_memory(&db, dn_memory::Forget::Conversation(&x.id.to_string())).unwrap();
        assert_eq!(gone, vec![it.id.clone()]);
        assert_eq!(rows(&db), 0, "no copy of the removed text is left");
        assert!(
            !turn(&db, &y, Locality::OnDevice)
                .unwrap()
                .text
                .contains("Lisbon")
        );

        // The person deletes a memory: the same.
        delete_memory(&db, &other.id).unwrap();
        assert_eq!(rows(&db), 0);
    }

    #[test]
    fn an_item_s_copies_and_all_copies_can_be_forgotten() {
        let (st, c) = setup();
        let db = st.db().unwrap();
        let it = remember(&db, "Prefers short answers.");
        turn(&db, &c, Locality::OnDevice).unwrap();
        assert_eq!(forget_item(&db, "someone-else").unwrap(), 0);
        assert_eq!(forget_item(&db, &it.id).unwrap(), 1);
        turn(&db, &c, Locality::OnDevice).unwrap();
        delete_all(&db).unwrap();
        let n: i64 = db
            .query_row("SELECT count(*) FROM app_chat_profile", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }
}
