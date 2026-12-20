//! Data origin and retention (ADR-0022; design `docs/design/data-origin.md`).
//!
//! - **Generations:** each origin's current generation and the highest one revoked.
//!   Content is stamped with the current generation; revoking moves to the next one, so
//!   content stored after a reconnect survives the earlier revocation.
//! - **Clock:** the time content is stamped with and the sweep compares against never goes
//!   below the highest time this database has seen, so setting the device clock back
//!   neither keeps content alive nor makes it look newer.
//! - **Removal:** [`remove_by_origin`] for dn-store's own tables (messages are redacted to a
//!   marker; a chat title made in a tagged run goes back to "Untitled chat"), and [`run`],
//!   which applies one removal to every storing crate in one transaction.
//! - **Sweep:** [`sweep`] works out which origins have content past their rule's age and
//!   removes it.

use crate::{Result, StoreError, now_ms};
use dn_core::origin::{OriginId, Origins, Removal, Rule, Stamp};
use rusqlite::{Connection, OptionalExtension, params};

/// dn-store migration #7.
pub(crate) const MIGRATION: &str = "
ALTER TABLE store_messages ADD COLUMN origins TEXT;
ALTER TABLE store_messages ADD COLUMN redacted_at INTEGER;
CREATE INDEX store_messages_origins ON store_messages (id) WHERE origins IS NOT NULL;
ALTER TABLE store_conversations ADD COLUMN title_origins TEXT;
CREATE INDEX store_conversations_title_origins ON store_conversations (id)
    WHERE title_origins IS NOT NULL;
CREATE TABLE store_origin_generations (
    origin        TEXT    PRIMARY KEY NOT NULL,
    generation    INTEGER NOT NULL CHECK (generation >= 1),
    revoked_up_to INTEGER NOT NULL DEFAULT 0 CHECK (revoked_up_to < generation),
    updated_at    INTEGER NOT NULL
);
CREATE TABLE store_origin_clock (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    high_ms INTEGER NOT NULL
);
";

/// #484: a message removed because its content expired keeps which service it came from,
/// so the person can search that service again. Only the origin id (`mcp:<server>`,
/// checked by [`OriginId`]): no content, no id from the service. Cleared when the service
/// is disconnected or its access revoked.
pub(crate) const HINT_MIGRATION: &str = "ALTER TABLE store_messages ADD COLUMN expired_from TEXT;";

/// A message whose content expired (#484): the service it came from, and the message's
/// own place and time in its chat. Nothing else is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHint {
    pub message_id: dn_core::Id,
    pub conversation_id: dn_core::Id,
    pub origin: OriginId,
    pub at_ms: i64,
}

const HINT_COLUMNS: &str = "id, conversation_id, expired_from, created_at";

fn hint_row(r: &rusqlite::Row) -> rusqlite::Result<(String, String, String, i64)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}

fn hint_of((id, conv, origin, at): (String, String, String, i64)) -> Result<SearchHint> {
    Ok(SearchHint {
        message_id: crate::chat::parse_id(&id)?,
        conversation_id: crate::chat::parse_id(&conv)?,
        origin: OriginId::new(&origin).map_err(invalid)?,
        at_ms: at,
    })
}

/// The search hint of one message, if its content expired and its service is still allowed.
pub fn search_hint(conn: &Connection, message_id: dn_core::Id) -> Result<Option<SearchHint>> {
    conn.query_row(
        &format!(
            "SELECT {HINT_COLUMNS} FROM store_messages
             WHERE id = ?1 AND expired_from IS NOT NULL AND redacted_at IS NOT NULL"
        ),
        [message_id.to_string()],
        hint_row,
    )
    .optional()?
    .map(hint_of)
    .transpose()
}

/// The search hints in these chats, oldest first.
pub fn search_hints(conn: &Connection, conversations: &[dn_core::Id]) -> Result<Vec<SearchHint>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {HINT_COLUMNS} FROM store_messages
         WHERE conversation_id = ?1 AND expired_from IS NOT NULL AND redacted_at IS NOT NULL
         ORDER BY created_at, id"
    ))?;
    let mut out = Vec::new();
    for c in conversations {
        for row in stmt.query_map([c.to_string()], hint_row)? {
            out.push(hint_of(row?)?);
        }
    }
    Ok(out)
}

/// The title a chat gets back when the one made from tagged content is removed.
pub const UNTITLED: &str = "Untitled chat";

fn invalid(e: impl std::fmt::Display) -> StoreError {
    StoreError::Invalid(e.to_string())
}

/// Now, never below the highest time this database has seen (which it then records).
pub fn clock_now(conn: &Connection) -> Result<i64> {
    observe_time(conn, now_ms())
}

/// How far ahead of this device's clock a time seen elsewhere may move the clock. A time
/// further ahead (a bad synced value, a clock briefly set to the future) would otherwise
/// stamp everything after it with that future time and keep it from expiring.
pub const MAX_AHEAD_MS: i64 = 60 * 60 * 1000;

/// Records `at_ms` (a time seen in synced data, say), capped at [`MAX_AHEAD_MS`] ahead of
/// this device's clock, and returns the clock: the highest time seen so far.
pub fn observe_time(conn: &Connection, at_ms: i64) -> Result<i64> {
    let at_ms = at_ms.min(now_ms().saturating_add(MAX_AHEAD_MS));
    conn.execute(
        "INSERT INTO store_origin_clock (id, high_ms) VALUES (1, ?1)
         ON CONFLICT (id) DO UPDATE SET high_ms = max(high_ms, excluded.high_ms)",
        [at_ms],
    )?;
    Ok(conn.query_row(
        "SELECT high_ms FROM store_origin_clock WHERE id = 1",
        [],
        |r| r.get(0),
    )?)
}

/// The stamp for content of `origin` stored now: its current generation, and the clock.
pub fn stamp(conn: &Connection, origin: &OriginId) -> Result<Stamp> {
    Ok(Stamp {
        generation: current_generation(conn, origin)?,
        first_at_ms: clock_now(conn)?,
    })
}

/// The generation content of `origin` is stamped with now (1 until the first revocation).
pub fn current_generation(conn: &Connection, origin: &OriginId) -> Result<u32> {
    let g: Option<i64> = conn
        .query_row(
            "SELECT generation FROM store_origin_generations WHERE origin = ?1",
            [origin.as_str()],
            |r| r.get(0),
        )
        .optional()?;
    u32::try_from(g.unwrap_or(1)).map_err(invalid)
}

/// The highest generation of `origin` revoked so far (0: none).
pub fn revoked_up_to(conn: &Connection, origin: &OriginId) -> Result<u32> {
    let g: Option<i64> = conn
        .query_row(
            "SELECT revoked_up_to FROM store_origin_generations WHERE origin = ?1",
            [origin.as_str()],
            |r| r.get(0),
        )
        .optional()?;
    u32::try_from(g.unwrap_or(0)).map_err(invalid)
}

/// Records that `origin` is revoked up to its current generation and moves it to the
/// next, so content stored after a reconnect is kept. Returns the removal to run.
pub fn revoke(conn: &Connection, origin: &OriginId) -> Result<Removal> {
    let current = current_generation(conn, origin)?;
    record_revocation(conn, origin, current)
}

/// Records a revocation up to `generation` (made here, or received from another device):
/// the current generation becomes at least `generation + 1`. Never lowers either number.
pub fn record_revocation(conn: &Connection, origin: &OriginId, generation: u32) -> Result<Removal> {
    let next = i64::from(generation) + 1;
    conn.execute(
        "INSERT INTO store_origin_generations (origin, generation, revoked_up_to, updated_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (origin) DO UPDATE SET
             revoked_up_to = max(revoked_up_to, excluded.revoked_up_to),
             generation = max(generation, excluded.generation),
             updated_at = excluded.updated_at",
        params![origin.as_str(), next, i64::from(generation), now_ms()],
    )?;
    Ok(Removal::Revoke {
        origin: origin.clone(),
        up_to_generation: generation,
    })
}

/// Whether content with `origins` may still be kept or brought back (an Undo): no origin of
/// it is revoked at its generation, and none is past its rule's age by the clock.
pub fn still_allowed(
    conn: &Connection,
    origins: &Origins,
    rule: impl Fn(&OriginId) -> Option<Rule>,
) -> Result<bool> {
    let now_ms = clock_now(conn)?;
    for (id, s) in origins.iter() {
        if s.generation <= revoked_up_to(conn, id)? {
            return Ok(false);
        }
        if let Some(max) = rule(id).and_then(|r| r.max_age_ms())
            && s.first_at_ms <= now_ms - max
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Refuses to store content of an origin generation already revoked: work that read it
/// before the revocation and writes after it (a reply still streaming, a memory being
/// made) must not bring it back.
pub fn check_writable(conn: &Connection, origins: &Origins) -> Result<()> {
    for (id, s) in origins.iter() {
        if s.generation <= revoked_up_to(conn, id)? {
            return Err(StoreError::OriginRemoved(id.to_string()));
        }
    }
    Ok(())
}

/// A storing crate's removal function (`remove_by_origin` next to its `migrations()`).
pub type RemoveFn = fn(&Connection, &Removal) -> rusqlite::Result<usize>;
/// A storing crate's `origins_present`.
pub type PresentFn = fn(&Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>>;

/// Revokes `origin` and removes its content in one transaction, so a crash can't leave the
/// revocation recorded and the content still there. Returns how many rows changed.
pub fn revoke_and_remove(
    conn: &mut Connection,
    origin: &OriginId,
    removers: &[RemoveFn],
) -> Result<usize> {
    let tx = conn.transaction()?;
    let removal = revoke(&tx, origin)?;
    let mut changed = 0;
    for remove in removers {
        changed += remove(&tx, &removal)?;
    }
    tx.commit()?;
    crate::checkpoint(conn);
    Ok(changed)
}

/// Every revocation recorded here, to apply again at start-up: content synced in after
/// a revocation, or left by work that was interrupted, goes too. Running one again does
/// no harm.
pub fn recorded_revocations(conn: &Connection) -> Result<Vec<Removal>> {
    let mut stmt = conn.prepare(
        "SELECT origin, revoked_up_to FROM store_origin_generations WHERE revoked_up_to > 0",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = Vec::new();
    for row in rows {
        let (origin, g) = row?;
        out.push(Removal::Revoke {
            origin: OriginId::new(&origin).map_err(invalid)?,
            up_to_generation: u32::try_from(g).map_err(invalid)?,
        });
    }
    Ok(out)
}

/// Applies `removal` to every storing crate, in the order given (copies first, the source
/// last), in one transaction. Returns how many rows changed; checkpoints the write-ahead
/// log when anything did, so removed text doesn't stay in old WAL frames.
pub fn run(conn: &mut Connection, removal: &Removal, removers: &[RemoveFn]) -> Result<usize> {
    let tx = conn.transaction()?;
    let mut changed = 0;
    for remove in removers {
        changed += remove(&tx, removal)?;
    }
    tx.commit()?;
    if changed > 0 {
        crate::checkpoint(conn);
    }
    Ok(changed)
}

/// Removes every origin's content past its rule's age, as of the clock. `rule` gives an
/// origin's rule (from the catalogue entry saved with its server); origins without one are
/// left alone. Returns how many rows changed.
pub fn sweep(
    conn: &mut Connection,
    rule: impl Fn(&OriginId) -> Option<Rule>,
    present: &[PresentFn],
    removers: &[RemoveFn],
) -> Result<usize> {
    let now = clock_now(conn)?;
    let mut origins: Vec<(OriginId, i64)> = Vec::new();
    for p in present {
        for (id, s) in p(conn)? {
            match origins.iter_mut().find(|(o, _)| *o == id) {
                Some((_, t)) => *t = (*t).min(s.first_at_ms),
                None => origins.push((id, s.first_at_ms)),
            }
        }
    }
    let mut changed = 0;
    for (id, oldest) in origins {
        let Some(max) = rule(&id).and_then(|r| r.max_age_ms()) else {
            continue;
        };
        let before_ms = now - max;
        if oldest <= before_ms {
            changed += run(
                conn,
                &Removal::Expire {
                    origin: id,
                    before_ms,
                },
                removers,
            )?;
        }
    }
    Ok(changed)
}

/// `WHERE` part matching rows whose `col` set holds `?1` for the removal (`?2`: the time
/// or generation bound). The id is bound, never written into SQL or a JSON path.
fn matching(col: &str, removal: &Removal) -> (String, i64) {
    let (field, op, bound) = match removal {
        Removal::Expire { before_ms, .. } => ("first_at_ms", "<=", *before_ms),
        Removal::Revoke {
            up_to_generation, ..
        } => ("generation", "<=", i64::from(*up_to_generation)),
    };
    (
        format!(
            "{col} IS NOT NULL AND EXISTS (SELECT 1 FROM json_each({col}) \
             WHERE key = ?1 AND json_extract(value, '$.{field}') {op} ?2)"
        ),
        bound,
    )
}

/// dn-store's own content: messages are redacted to the removal's marker (role, ids and
/// place in the chat stay; tool-call arguments and errors go), a running summary that
/// holds the content is deleted, and a chat title made in a tagged run goes back to
/// [`UNTITLED`].
pub fn remove_by_origin(conn: &Connection, removal: &Removal) -> rusqlite::Result<usize> {
    let origin = removal.origin().as_str();
    let marker = serde_json::json!([{ "type": "text", "text": removal.marker() }]).to_string();
    let now = now_ms();
    let (msg_where, bound) = matching("origins", removal);
    // An expired message keeps which service it came from (#484); a revoked one doesn't.
    let expired_from = match removal {
        Removal::Expire { .. } => Some(origin),
        Removal::Revoke { .. } => None,
    };
    // Tool calls keep their id and name (a later tool result answers them); their
    // arguments, which may quote the content, go.
    let mut changed = conn.execute(
        &format!(
            "UPDATE store_messages SET
                 content = ?3,
                 tool_calls = (SELECT coalesce(json_group_array(json_set(value, '$.arguments', json('{{}}'))), '[]')
                               FROM json_each(store_messages.tool_calls)),
                 error = NULL,
                 web_citations = '[]',
                 search_suggestions = NULL,
                 expired_from = ?5,
                 redacted_at = ?4,
                 updated_at = ?4
             WHERE {msg_where} AND redacted_at IS NULL"
        ),
        params![origin, bound, marker, now, expired_from],
    )?;
    // Access ended: no search of that service is offered any more, from any marker.
    if let Removal::Revoke { .. } = removal {
        conn.execute(
            "UPDATE store_messages SET expired_from = NULL WHERE expired_from = ?1",
            [origin],
        )?;
    }
    // A summary of tagged content goes whole: the next long turn summarises what's left.
    let (sum_where, bound) = matching("origins", removal);
    changed += conn.execute(
        &format!("DELETE FROM store_summaries WHERE {sum_where}"),
        params![origin, bound],
    )?;
    let (title_where, bound) = matching("title_origins", removal);
    changed += conn.execute(
        &format!(
            "UPDATE store_conversations SET title = ?3, title_origins = NULL, updated_at = ?4
             WHERE {title_where}"
        ),
        params![origin, bound, UNTITLED, now],
    )?;
    Ok(changed)
}

/// Origins in dn-store's own rows, with their oldest time.
pub fn origins_present(conn: &Connection) -> rusqlite::Result<Vec<(OriginId, Stamp)>> {
    let mut stmt = conn.prepare(
        "SELECT j.key, min(json_extract(j.value, '$.first_at_ms')),
                min(json_extract(j.value, '$.generation'))
         FROM (SELECT origins AS o FROM store_messages
               WHERE origins IS NOT NULL AND redacted_at IS NULL
               UNION ALL
               SELECT title_origins FROM store_conversations WHERE title_origins IS NOT NULL
               UNION ALL
               SELECT origins FROM store_summaries WHERE origins IS NOT NULL) t,
              json_each(t.o) j
         GROUP BY j.key",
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
        // A stored id that isn't valid can't have been written by this code. Fail the sweep
        // rather than skip it: skipped content would never expire.
        let id = OriginId::new(&id).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e))
        })?;
        out.push((
            id,
            Stamp {
                generation: u32::try_from(generation).unwrap_or(u32::MAX),
                first_at_ms,
            },
        ));
    }
    Ok(out)
}

/// Sets a chat's title made from content with `origins` (a title generated in a tagged
/// run), with its origins in the same write, so removal puts it back to [`UNTITLED`]. A
/// title of a revoked generation, arriving late, isn't set (`OriginRemoved`).
pub fn set_generated_title(
    conn: &Connection,
    conversation_id: dn_core::Id,
    title: &str,
    origins: &Origins,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    check_writable(&tx, origins)?;
    let n = tx.execute(
        "UPDATE store_conversations SET title = ?2, title_origins = ?3, updated_at = ?4
         WHERE id = ?1 AND deleted_at IS NULL",
        params![
            conversation_id.to_string(),
            title,
            origins.to_json(),
            now_ms()
        ],
    )?;
    if n == 0 {
        return Err(StoreError::NotFound(format!(
            "conversation {conversation_id}"
        )));
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{self, MessageOutcome, MessageStatus, NewMessage};
    use dn_core::chat::{ContentPart, Role, ToolCall};
    use dn_core::origin::{MARKER_EXPIRED, MARKER_REVOKED, rule_named};

    const SENTINEL: &str = "sentinel-7f3a-mail-body";

    fn db() -> Connection {
        crate::open_in_memory(&[]).unwrap()
    }

    fn id(s: &str) -> OriginId {
        OriginId::new(s).unwrap()
    }

    fn tagged(origin: &str, generation: u32, at: i64) -> Origins {
        Origins::one(
            id(origin),
            Stamp {
                generation,
                first_at_ms: at,
            },
        )
    }

    /// Every text value in every table (FTS shadow tables included), to look for content
    /// that should be gone.
    fn everything(conn: &Connection) -> String {
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        let mut out = String::new();
        for t in tables {
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
            let n = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(r) = rows.next().unwrap() {
                for i in 0..n {
                    if let Ok(Some(s)) = r.get::<_, Option<String>>(i) {
                        out.push_str(&s);
                        out.push('\n');
                    }
                }
            }
        }
        out
    }

    #[test]
    fn generations_move_on_and_never_go_back() {
        let c = db();
        let g = id("mcp:gmail");
        assert_eq!(current_generation(&c, &g).unwrap(), 1);
        assert_eq!(revoked_up_to(&c, &g).unwrap(), 0);
        assert_eq!(
            revoke(&c, &g).unwrap(),
            Removal::Revoke {
                origin: g.clone(),
                up_to_generation: 1
            }
        );
        assert_eq!(current_generation(&c, &g).unwrap(), 2);
        // A revocation from another device, further on.
        record_revocation(&c, &g, 4).unwrap();
        assert_eq!(
            (
                current_generation(&c, &g).unwrap(),
                revoked_up_to(&c, &g).unwrap()
            ),
            (5, 4)
        );
        // An older one arriving late lowers nothing.
        record_revocation(&c, &g, 2).unwrap();
        assert_eq!(
            (
                current_generation(&c, &g).unwrap(),
                revoked_up_to(&c, &g).unwrap()
            ),
            (5, 4)
        );
        assert_eq!(stamp(&c, &g).unwrap().generation, 5);
    }

    /// A purge racing work still in flight: a write carrying the revoked generation,
    /// arriving after the revocation, is refused; the next generation is stored.
    #[test]
    fn content_of_a_revoked_generation_arriving_late_is_refused() {
        let c = db();
        let conv = chat::create_conversation(&c, "x").unwrap();
        let g = id("mcp:gmail");
        let before = stamp(&c, &g).unwrap();
        let reply =
            chat::add_message(&c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        revoke(&c, &g).unwrap();
        let late = Origins::one(g.clone(), before);
        assert!(matches!(
            chat::add_message(
                &c,
                conv.id,
                NewMessage::tool_result("c", SENTINEL).with_origins(late.clone())
            ),
            Err(StoreError::OriginRemoved(_))
        ));
        // A reply that already holds the content: refused, and redacted in the same step,
        // so the content never stays untagged.
        chat::finish_message(
            &c,
            reply.id,
            MessageOutcome {
                content: vec![ContentPart::Text {
                    text: SENTINEL.into(),
                }],
                tool_calls: vec![ToolCall {
                    id: "t".into(),
                    name: "x".into(),
                    arguments: serde_json::json!({ "q": SENTINEL }),
                }],
                status: MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![dn_core::chat::WebCitation {
                    url: "https://example.org/".into(),
                    title: None,
                    cited_text: Some(SENTINEL.into()),
                }],
                search_suggestions: None,
            },
        )
        .unwrap();
        assert!(matches!(
            chat::add_message_origins(&c, reply.id, &late),
            Err(StoreError::OriginRemoved(_))
        ));
        let got = chat::list_messages(&c, conv.id).unwrap();
        let r = got.iter().find(|m| m.id == reply.id).unwrap();
        assert!(r.redacted && r.text() == MARKER_REVOKED && !r.origins.is_empty());
        assert!(!everything(&c).contains(SENTINEL));
        let now = Origins::one(g.clone(), stamp(&c, &g).unwrap());
        chat::add_message(
            &c,
            conv.id,
            NewMessage::tool_result("d", "fine").with_origins(now),
        )
        .unwrap();
    }

    /// A revoked origin's content goes from a version that isn't shown too: removal runs
    /// over every row, not the shown path.
    #[test]
    fn a_revoked_origin_leaves_no_content_in_a_hidden_version() {
        let mut c = db();
        chat::set_versions_on(&c, true).unwrap();
        let conv = chat::create_conversation(&c, "x").unwrap();
        let g = id("mcp:gmail");
        let tagged = Origins::one(g.clone(), stamp(&c, &g).unwrap());
        let q = chat::add_message(&c, conv.id, NewMessage::user_text("q")).unwrap();
        chat::add_message(
            &c,
            conv.id,
            NewMessage::tool_result("d", SENTINEL).with_origins(tagged),
        )
        .unwrap();
        // A new version of the question hides that answer.
        chat::edit_message(&c, conv.id, q.id, NewMessage::user_text("q2")).unwrap();
        assert!(
            !chat::list_messages(&c, conv.id)
                .unwrap()
                .iter()
                .any(|m| m.text().contains(SENTINEL))
        );
        assert!(everything(&c).contains(SENTINEL), "kept, hidden");
        revoke_and_remove(&mut c, &g, &[remove_by_origin]).unwrap();
        assert!(!everything(&c).contains(SENTINEL));
    }

    /// Security review: a far-future time can't freeze the clock; a reply finishing after a
    /// revocation is stored as the marker, never as untagged text; a late title isn't set;
    /// the person's own title is kept; a revocation is one transaction and is re-applied.
    #[test]
    fn late_writes_far_future_times_and_crashes_dont_keep_content() {
        let mut c = db();
        let far = now_ms() + 10 * 365 * 24 * 60 * 60 * 1000;
        assert!(observe_time(&c, far).unwrap() <= now_ms() + MAX_AHEAD_MS);

        let conv = chat::create_conversation(&c, "x").unwrap();
        let g = id("mcp:gmail");
        let old = Origins::one(g.clone(), stamp(&c, &g).unwrap());
        let reply =
            chat::add_message(&c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        assert_eq!(
            revoke_and_remove(&mut c, &g, &[remove_by_origin]).unwrap(),
            0
        );
        chat::finish_message_with_origins(
            &c,
            reply.id,
            MessageOutcome {
                content: vec![ContentPart::Text {
                    text: SENTINEL.into(),
                }],
                tool_calls: vec![],
                status: MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![dn_core::chat::WebCitation {
                    url: "https://example.org/".into(),
                    title: None,
                    cited_text: Some(SENTINEL.into()),
                }],
                search_suggestions: None,
            },
            &old,
        )
        .unwrap();
        let got = chat::list_messages(&c, conv.id).unwrap();
        assert!(got[0].redacted && got[0].text() == MARKER_REVOKED);
        assert!(!got[0].origins.is_empty(), "still tagged");
        assert!(matches!(
            set_generated_title(&c, conv.id, SENTINEL, &old),
            Err(StoreError::OriginRemoved(_))
        ));
        assert!(!everything(&c).contains(SENTINEL));
        assert_eq!(
            recorded_revocations(&c).unwrap(),
            vec![Removal::Revoke {
                origin: g.clone(),
                up_to_generation: 1
            }]
        );

        // The person's title is theirs: a later removal doesn't reset it.
        let now = Origins::one(g.clone(), stamp(&c, &g).unwrap());
        set_generated_title(&c, conv.id, "Generated", &now).unwrap();
        assert_eq!(
            chat::get_conversation(&c, conv.id).unwrap().title_origins,
            now
        );
        chat::rename_conversation(&c, conv.id, "My own").unwrap();
        assert!(
            chat::get_conversation(&c, conv.id)
                .unwrap()
                .title_origins
                .is_empty()
        );
        revoke_and_remove(&mut c, &g, &[remove_by_origin]).unwrap();
        assert_eq!(chat::get_conversation(&c, conv.id).unwrap().title, "My own");
    }

    /// Security review: rows from another device keep their origins; content of a revoked
    /// generation isn't stored; a synced redaction wins over content here; a synced title of
    /// a revoked generation comes in as "Untitled chat".
    #[test]
    fn synced_rows_keep_their_origins_and_redaction_wins() {
        use crate::sync_rows::{self, MessageRow};
        let c = db();
        let conv = chat::create_conversation(&c, "x").unwrap();
        let g = id("mcp:gmail");
        let gen1 = Origins::one(g.clone(), stamp(&c, &g).unwrap()).to_json();
        let row = |text: &str, origins: Option<String>, redacted_at: Option<i64>| MessageRow {
            id: dn_core::Id::new().to_string(),
            conversation_id: conv.id.to_string(),
            role: "tool".into(),
            content: serde_json::json!([{ "type": "text", "text": text }]).to_string(),
            tool_calls: "[]".into(),
            tool_call_id: Some("c".into()),
            model: None,
            status: "complete".into(),
            finish_reason: None,
            error: None,
            created_at: 1,
            updated_at: 1,
            origins,
            redacted_at,
            web_citations: None,
            parent_id: None,
        };
        let tagged_row = row(SENTINEL, gen1.clone(), None);
        assert!(sync_rows::insert_message(&c, &tagged_row, None).unwrap());
        assert!(
            !chat::list_messages(&c, conv.id).unwrap()[0]
                .origins
                .is_empty()
        );

        // The other device redacted it: the redaction wins here.
        let mut redacted = tagged_row.clone();
        redacted.content =
            serde_json::json!([{ "type": "text", "text": MARKER_REVOKED }]).to_string();
        redacted.redacted_at = Some(5);
        sync_rows::insert_message(&c, &redacted, None).unwrap();
        // Content arriving again afterwards doesn't bring it back.
        sync_rows::insert_message(&c, &tagged_row, None).unwrap();
        assert_eq!(
            chat::list_messages(&c, conv.id).unwrap()[0].text(),
            MARKER_REVOKED
        );

        // After a revocation, content of that generation from another device isn't stored.
        revoke(&c, &g).unwrap();
        assert!(matches!(
            sync_rows::insert_message(&c, &row(SENTINEL, gen1.clone(), None), None),
            Err(StoreError::OriginRemoved(_))
        ));
        let mut chat_row = sync_rows::chat(&c, &conv.id.to_string()).unwrap().unwrap();
        chat_row.title = SENTINEL.into();
        chat_row.title_origins = gen1;
        sync_rows::put_chat(&c, &chat_row).unwrap();
        assert_eq!(chat::get_conversation(&c, conv.id).unwrap().title, UNTITLED);
        assert!(!everything(&c).contains(SENTINEL));
    }

    #[test]
    fn the_clock_never_goes_back() {
        let c = db();
        let far = now_ms() + MAX_AHEAD_MS / 2;
        assert_eq!(observe_time(&c, far).unwrap(), far);
        // The device clock is behind what was seen: the clock stays at the highest.
        assert_eq!(clock_now(&c).unwrap(), far);
        assert!(stamp(&c, &id("mcp:gmail")).unwrap().first_at_ms >= far);
    }

    fn chat_with_mail(c: &Connection) -> (dn_core::Id, Vec<dn_core::Id>) {
        let conv = chat::create_conversation(c, "Mail chat").unwrap();
        let gmail = tagged("mcp:gmail", 1, 1_000);
        let user = chat::add_message(c, conv.id, NewMessage::user_text("what's new?")).unwrap();
        let tool = chat::add_message(
            c,
            conv.id,
            NewMessage::tool_result("call-1", format!("From: Ann. {SENTINEL}"))
                .with_origins(gmail.clone()),
        )
        .unwrap();
        let answer =
            chat::add_message(c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        chat::finish_message_with_origins(
            c,
            answer.id,
            MessageOutcome {
                content: vec![ContentPart::Text {
                    text: format!("Ann wrote: {SENTINEL}"),
                }],
                tool_calls: vec![ToolCall {
                    id: "call-2".into(),
                    name: "mcp__gmail__search_threads".into(),
                    arguments: serde_json::json!({ "query": SENTINEL }),
                }],
                status: MessageStatus::Complete,
                finish_reason: None,
                error: Some(format!("partly: {SENTINEL}")),
                web_citations: vec![dn_core::chat::WebCitation {
                    url: "https://example.org/".into(),
                    title: None,
                    cited_text: Some(SENTINEL.into()),
                }],
                search_suggestions: None,
            },
            &gmail,
        )
        .unwrap();
        let notes = chat::add_message(
            c,
            conv.id,
            NewMessage::tool_result("call-3", "a note").with_origins(tagged("mcp:notes", 1, 1_000)),
        )
        .unwrap();
        set_generated_title(c, conv.id, &format!("About {SENTINEL}"), &gmail).unwrap();
        (conv.id, vec![user.id, tool.id, answer.id, notes.id])
    }

    #[test]
    fn expiry_redacts_tagged_messages_and_keeps_the_rest() {
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        let removers: &[RemoveFn] = &[remove_by_origin];
        let expire = |before_ms| Removal::Expire {
            origin: id("mcp:gmail"),
            before_ms,
        };
        assert_eq!(run(&mut c, &expire(999), removers).unwrap(), 0);
        assert!(everything(&c).contains(SENTINEL));

        assert_eq!(
            run(&mut c, &expire(1_000), removers).unwrap(),
            3,
            "two messages and the title"
        );
        let msgs = chat::list_messages(&c, conv).unwrap();
        let by = |i: usize| msgs.iter().find(|m| m.id == ids[i]).unwrap();
        assert_eq!(by(0).text(), "what's new?");
        assert!(!by(0).redacted);
        for i in [1, 2] {
            assert!(by(i).redacted);
            assert_eq!(by(i).text(), MARKER_EXPIRED);
        }
        // The answer's tool call keeps its id and name, not its arguments.
        assert_eq!(by(2).tool_calls[0].id, "call-2");
        assert_eq!(by(2).tool_calls[0].arguments, serde_json::json!({}));
        assert_eq!(by(2).error, None);
        assert_eq!(by(1).role, Role::Tool);
        // Another origin stays.
        assert_eq!(by(3).text(), "a note");
        assert_eq!(chat::get_conversation(&c, conv).unwrap().title, UNTITLED);
        assert!(
            !everything(&c).contains(SENTINEL),
            "no copy left anywhere in the database"
        );
    }

    /// #484: an expired message keeps only which service it came from and its own place and
    /// time, as a typed hint; no content and nothing from the service (no message id).
    #[test]
    fn an_expired_message_keeps_only_its_origin_as_a_search_hint() {
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        let removers: &[RemoveFn] = &[remove_by_origin];
        let expire = Removal::Expire {
            origin: id("mcp:gmail"),
            before_ms: 1_000,
        };
        run(&mut c, &expire, removers).unwrap();
        let msgs = chat::list_messages(&c, conv).unwrap();
        let hint = search_hint(&c, ids[1]).unwrap().expect("a hint");
        assert_eq!(hint.origin, id("mcp:gmail"));
        assert_eq!(hint.conversation_id, conv);
        let marker = msgs.iter().find(|m| m.id == ids[1]).unwrap();
        assert_eq!(hint.at_ms, marker.created_at);
        assert_eq!(marker.text(), MARKER_EXPIRED);
        // The hint column holds the origin id and nothing else.
        let stored: Vec<String> = c
            .prepare("SELECT expired_from FROM store_messages WHERE expired_from IS NOT NULL")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(stored, ["mcp:gmail", "mcp:gmail"]);
        assert!(!everything(&c).contains(SENTINEL));
        // A message that wasn't removed, or came from elsewhere, has no hint.
        assert_eq!(search_hint(&c, ids[0]).unwrap(), None);
        assert_eq!(search_hint(&c, ids[3]).unwrap(), None);
        let all = search_hints(&c, &[conv]).unwrap();
        assert_eq!(
            all.iter().map(|h| h.message_id).collect::<Vec<_>>(),
            [ids[1], ids[2]]
        );
    }

    /// #484: when access ends, every search hint of that service goes, and a message
    /// removed by the revocation itself never gets one.
    #[test]
    fn revocation_clears_search_hints_and_leaves_none() {
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        let removers: &[RemoveFn] = &[remove_by_origin];
        let expire = Removal::Expire {
            origin: id("mcp:gmail"),
            before_ms: 1_000,
        };
        run(&mut c, &expire, removers).unwrap();
        assert_eq!(search_hints(&c, &[conv]).unwrap().len(), 2);
        revoke_and_remove(&mut c, &id("mcp:gmail"), removers).unwrap();
        assert!(search_hints(&c, &[conv]).unwrap().is_empty());
        assert_eq!(search_hint(&c, ids[1]).unwrap(), None);

        // Revoked before it expired: removed, with no hint.
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        revoke_and_remove(&mut c, &id("mcp:gmail"), removers).unwrap();
        let msgs = chat::list_messages(&c, conv).unwrap();
        assert!(msgs.iter().find(|m| m.id == ids[1]).unwrap().redacted);
        assert!(search_hints(&c, &[conv]).unwrap().is_empty());
    }

    #[test]
    fn revocation_removes_older_generations_only_and_says_so() {
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        let g = id("mcp:gmail");
        let removal = revoke(&c, &g).unwrap();
        // Content stored after reconnecting has the next generation and stays.
        let later = chat::add_message(
            &c,
            conv,
            NewMessage::tool_result("call-9", "after reconnect")
                .with_origins(Origins::one(g.clone(), stamp(&c, &g).unwrap())),
        )
        .unwrap();
        run(&mut c, &removal, &[remove_by_origin]).unwrap();
        let msgs = chat::list_messages(&c, conv).unwrap();
        assert_eq!(
            msgs.iter().find(|m| m.id == ids[1]).unwrap().text(),
            MARKER_REVOKED
        );
        assert_eq!(
            msgs.iter().find(|m| m.id == later.id).unwrap().text(),
            "after reconnect"
        );
        // Undo can't bring back content of a revoked generation.
        let rule = |_: &OriginId| rule_named("provider_mail");
        assert!(!still_allowed(&c, &tagged("mcp:gmail", 1, now_ms()), rule).unwrap());
        assert!(still_allowed(&c, &tagged("mcp:gmail", 2, now_ms()), rule).unwrap());
        // Nor content past its age.
        assert!(!still_allowed(&c, &tagged("mcp:gmail", 2, 0), rule).unwrap());
    }

    #[test]
    fn a_stream_finishing_after_removal_keeps_the_marker() {
        let mut c = db();
        let conv = chat::create_conversation(&c, "x").unwrap();
        let m = chat::add_message(&c, conv.id, NewMessage::assistant_placeholder(None)).unwrap();
        chat::add_message_origins(&c, m.id, &tagged("mcp:gmail", 1, 1_000)).unwrap();
        run(
            &mut c,
            &Removal::Revoke {
                origin: id("mcp:gmail"),
                up_to_generation: 1,
            },
            &[remove_by_origin],
        )
        .unwrap();
        chat::finish_message(
            &c,
            m.id,
            MessageOutcome {
                content: vec![ContentPart::Text {
                    text: SENTINEL.into(),
                }],
                tool_calls: vec![],
                status: MessageStatus::Complete,
                finish_reason: None,
                error: None,
                web_citations: vec![dn_core::chat::WebCitation {
                    url: "https://example.org/".into(),
                    title: None,
                    cited_text: Some(SENTINEL.into()),
                }],
                search_suggestions: None,
            },
        )
        .unwrap();
        let got = chat::list_messages(&c, conv.id).unwrap();
        assert_eq!(got[0].text(), MARKER_REVOKED);
        assert_eq!(got[0].status, MessageStatus::Complete);
        assert!(!everything(&c).contains(SENTINEL));
    }

    #[test]
    fn the_sweep_expires_by_rule_and_leaves_unruled_origins() {
        let mut c = db();
        let (conv, ids) = chat_with_mail(&c);
        let rule = |o: &OriginId| {
            (o.as_str() == "mcp:gmail").then(|| rule_named("provider_mail").unwrap())
        };
        // first_at 1000 is far past 30 days.
        let n = sweep(&mut c, rule, &[origins_present], &[remove_by_origin]).unwrap();
        assert_eq!(n, 3);
        let msgs = chat::list_messages(&c, conv).unwrap();
        assert!(msgs.iter().find(|m| m.id == ids[1]).unwrap().redacted);
        assert!(
            !msgs.iter().find(|m| m.id == ids[3]).unwrap().redacted,
            "mcp:notes has no rule"
        );
        // Nothing more to do; redacted rows aren't counted as present.
        assert_eq!(
            sweep(&mut c, rule, &[origins_present], &[remove_by_origin]).unwrap(),
            0
        );
        assert_eq!(origins_present(&c).unwrap().len(), 1);
    }

    #[test]
    fn a_damaged_origin_fails_the_sweep_rather_than_hiding_content() {
        let mut c = db();
        let conv = chat::create_conversation(&c, "x").unwrap();
        let m = chat::add_message(&c, conv.id, NewMessage::user_text("hi")).unwrap();
        c.execute(
            "UPDATE store_messages SET origins = '{\"bad id\":{\"generation\":1,\"first_at_ms\":1}}' WHERE id = ?1",
            [m.id.to_string()],
        )
        .unwrap();
        assert!(
            sweep(
                &mut c,
                |_| rule_named("provider_mail"),
                &[origins_present],
                &[remove_by_origin]
            )
            .is_err()
        );
        assert!(
            chat::list_messages(&c, conv.id).is_err(),
            "reading it fails too, never as untagged"
        );
    }
}
