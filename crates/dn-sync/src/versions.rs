//! When message versions switch on for a sync group (`docs/design/dn-sync.md` §6.3.1,
//! ADR-0007 Amendment A).
//!
//! A device below protocol minor 10 orders a chat by time only: it would show a new version
//! inline after the old one's answer and give both to its model. So versions stay off until
//! every member is at minor 10, and once they're on, no device below 10 may sync again.
//!
//! **On the Node:** `sync_member_minor` holds the minor each member reported at its last
//! sync or at pairing. The Node switches versions on by itself, recorded once in
//! `sync_versions_on`, when every current member is at 10 or above; a member with no row
//! counts as below 10. It checks at every sync start, at pairing and at removal, under the
//! same lock as admission. From then on it refuses a device below 10 at every exchange.
//!
//! **On a device:** `sync_versions_seen` remembers that this device has seen the group's
//! flag. It turns versions on in its store, and is sent back at every sync start, so a Node
//! restored from a backup learns it before it admits anyone else.

use crate::identity::DeviceId;
use crate::membership::Chain;
use crate::{Result, SyncError};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

/// The first protocol minor that keeps message versions.
pub const VERSIONS_MINOR: u16 = 10;

/// Why the Node refuses a device below minor 10 once versions are on.
pub const UPDATE_FOR_VERSIONS: &str = "update Almend on this device to sync: the other devices \
     in this group keep message versions, which this version can't show";

pub(crate) const MIGRATION: &str = "
CREATE TABLE sync_member_minor (
    device  TEXT    PRIMARY KEY NOT NULL,
    minor   INTEGER NOT NULL,
    seen_at INTEGER NOT NULL
);
CREATE TABLE sync_versions_on (
    id    INTEGER PRIMARY KEY CHECK (id = 1),
    on_at INTEGER NOT NULL
);
CREATE TABLE sync_versions_seen (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    seen_at INTEGER NOT NULL
);
";

/// On devices: the minors of the group's members as the Node last told them, for the hint
/// "Versions turn on once … is updated", and the forks made on two devices at the same time,
/// for "Continued on two devices".
pub(crate) const MIGRATION_SHOWN: &str = "
CREATE TABLE sync_group_minor (
    device TEXT    PRIMARY KEY NOT NULL,
    minor  INTEGER NOT NULL
);
CREATE TABLE sync_message_fork (
    after  TEXT NOT NULL,
    device TEXT NOT NULL,
    chat   TEXT NOT NULL,
    PRIMARY KEY (after, device)
);
CREATE INDEX sync_message_fork_chat ON sync_message_fork (chat);
";

/// On devices: keeps the members' minors from the Node's answer, replacing the last ones.
/// A Node below minor 10 sends none: it is kept as the one member below 10.
pub fn remember_minors(
    conn: &Connection,
    node: DeviceId,
    minors: &BTreeMap<String, u16>,
) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM sync_group_minor", [])?;
    let node_only = BTreeMap::from([(node.to_hex(), 0)]);
    let rows = if minors.is_empty() {
        &node_only
    } else {
        minors
    };
    for (device, minor) in rows {
        tx.execute(
            "INSERT INTO sync_group_minor (device, minor) VALUES (?1, ?2)",
            params![device, minor],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// On devices: the members' minors as last kept, by device id (hex). Empty before the first
/// sync with a Node.
pub fn group_minors(conn: &Connection) -> Result<BTreeMap<String, u16>> {
    let mut stmt = conn.prepare("SELECT device, minor FROM sync_group_minor")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut out = BTreeMap::new();
    for row in rows {
        let (device, minor) = row?;
        out.insert(device, u16::try_from(minor).unwrap_or(0));
    }
    Ok(out)
}

/// On devices: the message `after`, in the chat `chat`, was continued on each of `devices` at
/// the same time.
pub fn note_fork(conn: &Connection, chat: &str, after: &str, devices: &[DeviceId]) -> Result<()> {
    for d in devices {
        conn.execute(
            "INSERT OR IGNORE INTO sync_message_fork (after, device, chat) VALUES (?1, ?2, ?3)",
            params![after, d.to_hex(), chat],
        )?;
    }
    Ok(())
}

/// On devices: the messages of `chat` continued on two or more devices at the same time,
/// each with those devices (hex ids, sorted).
pub fn forks(conn: &Connection, chat: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut stmt = conn.prepare(
        "SELECT after, device FROM sync_message_fork WHERE chat = ?1 ORDER BY after, device",
    )?;
    let rows = stmt.query_map([chat], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for row in rows {
        let (after, device) = row?;
        out.entry(after).or_default().push(device);
    }
    Ok(out)
}

/// The most characters of a device name shown in a versions notice.
pub const SHOWN_NAME_CHARS: usize = 40;

/// A device name as versions notices show it: control and format characters (direction marks
/// included) left out, spaces collapsed, and at most [`SHOWN_NAME_CHARS`] characters.
pub fn shown_name(name: &str) -> String {
    // Format characters that hide or turn text: soft hyphen, the Arabic letter mark,
    // zero-width and joiner characters, direction marks and isolates, interlinear marks, tag
    // characters and variation selectors, and characters that draw nothing (the Braille
    // blank and the Hangul fillers).
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2060}'..='\u{206f}' | '\u{fff9}'..='\u{fffb}' | '\u{202a}'..='\u{202e}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}' | '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'))
        .collect();
    let words: Vec<&str> = clean.split_whitespace().collect();
    let joined = words.join(" ");
    if joined.chars().count() <= SHOWN_NAME_CHARS {
        return if joined.is_empty() {
            "a device".into()
        } else {
            joined
        };
    }
    let mut cut: String = joined.chars().take(SHOWN_NAME_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// On devices: forgets the fork at `after`, once it no longer has two versions here.
pub fn forget_fork(conn: &Connection, after: &str) -> Result<()> {
    conn.execute("DELETE FROM sync_message_fork WHERE after = ?1", [after])?;
    Ok(())
}

/// On devices: forgets the forks of chats deleted for good.
pub fn forget_chat_forks(conn: &Connection, chats: &[String]) -> Result<()> {
    for chat in chats {
        conn.execute("DELETE FROM sync_message_fork WHERE chat = ?1", [chat])?;
    }
    Ok(())
}

/// On the Node: the minor `device` reported, now.
pub fn record_minor(conn: &Connection, device: DeviceId, minor: u16, now_ms: u64) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_member_minor (device, minor, seen_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (device) DO UPDATE SET minor = excluded.minor, seen_at = excluded.seen_at",
        params![device.to_hex(), minor, now_ms as i64],
    )?;
    Ok(())
}

/// On the Node: a removed member's row goes with it.
pub fn forget_member(conn: &Connection, device: DeviceId) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_member_minor WHERE device = ?1",
        [device.to_hex()],
    )?;
    Ok(())
}

/// On the Node: whether versions are on for the group.
pub fn is_on(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM sync_versions_on WHERE id = 1",
            [],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// On the Node: records that versions are on. Doing it again changes nothing.
pub fn switch_on(conn: &Connection, now_ms: u64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_versions_on (id, on_at) VALUES (1, ?1)",
        [now_ms as i64],
    )?;
    Ok(())
}

/// On the Node: the minor of each current member, the Node at this build's: every member of
/// `chain`, and every device on the list (`sync_devices`) that isn't removed, so a device paired
/// but not yet added to the chain counts too. A member with no row reads as 0: not seen since
/// it updated.
pub fn minors(conn: &Connection, chain: &Chain) -> Result<BTreeMap<String, u16>> {
    let me = chain.node().id();
    let mut ids: Vec<String> = chain.current_members().map(|(d, _)| d.to_hex()).collect();
    {
        let mut stmt = conn.prepare("SELECT id FROM sync_devices WHERE removed_at IS NULL")?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
            ids.push(id?);
        }
    }
    let mut out = BTreeMap::new();
    for device in ids {
        let minor = if device == me.to_hex() {
            crate::transport::PROTOCOL_MINOR
        } else {
            conn.query_row(
                "SELECT minor FROM sync_member_minor WHERE device = ?1",
                [&device],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .and_then(|m| u16::try_from(m).ok())
            .unwrap_or(0)
        };
        out.insert(device, minor);
    }
    Ok(out)
}

/// On the Node: whether a device's claim that versions were on (`SyncStart.versions_on`) is
/// taken. Only from a device at [`VERSIONS_MINOR`] or later, and never while a current member
/// was last seen below it: such a member's device can't show versions. The claim is for a Node
/// restored from a backup, whose `sync_member_minor` starts empty: until it sees each member
/// again, nobody is recorded below 10, so the claim of a device that has seen versions on is
/// taken, and a device below 10 is then refused at its next sync.
pub fn honors_claim(conn: &Connection, chain: &Chain, peer_minor: u16) -> Result<bool> {
    if peer_minor < VERSIONS_MINOR {
        return Ok(false);
    }
    let me = chain.node().id().to_hex();
    for (device, minor) in minors(conn, chain)? {
        if device == me {
            continue;
        }
        let recorded: Option<i64> = conn
            .query_row(
                "SELECT minor FROM sync_member_minor WHERE device = ?1",
                [&device],
                |r| r.get(0),
            )
            .optional()?;
        if recorded.is_some() && minor < VERSIONS_MINOR {
            return Ok(false);
        }
    }
    Ok(true)
}

/// On the Node: switches versions on if every current member of `chain` is at
/// [`VERSIONS_MINOR`] or later. Call under the group lock, after the change that may allow
/// it (a sync start, a removal), in the same transaction. Returns whether versions are on.
pub fn check(conn: &Connection, chain: &Chain, now_ms: u64) -> Result<bool> {
    if is_on(conn)? {
        return Ok(true);
    }
    let all = minors(conn, chain)?;
    if !all.is_empty() && all.values().all(|m| *m >= VERSIONS_MINOR) {
        switch_on(conn, now_ms)?;
        return Ok(true);
    }
    Ok(false)
}

/// On the Node: refuses a device below minor 10 once versions are on.
pub fn admit(conn: &Connection, peer_minor: u16) -> Result<()> {
    if peer_minor < VERSIONS_MINOR && is_on(conn)? {
        return Err(SyncError::Refused(UPDATE_FOR_VERSIONS.into()));
    }
    Ok(())
}

/// On a device: whether it has seen versions on in its group.
pub fn seen(conn: &Connection) -> Result<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM sync_versions_seen WHERE id = 1", [], |_| {
            Ok(())
        })
        .optional()?
        .is_some())
}

/// On a device: remembers that its group has versions on, and turns them on in the store.
pub fn mark_seen(conn: &Connection, now_ms: u64) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO sync_versions_seen (id, seen_at) VALUES (1, ?1)",
        [now_ms as i64],
    )?;
    dn_store::chat::turn_versions_on(conn).map_err(|e| SyncError::Store(e.to_string()))?;
    Ok(())
}

/// On a device leaving its group: forgets the group's flag, its members' minors and the forks
/// made in it.
pub fn forget_seen(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "DELETE FROM sync_versions_seen; DELETE FROM sync_group_minor;
         DELETE FROM sync_message_fork;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", crate::migrations())])
            .unwrap()
    }

    #[test]
    fn once_on_a_device_below_ten_is_refused_and_it_stays_on() {
        let conn = db();
        admit(&conn, 9).unwrap();
        switch_on(&conn, 1).unwrap();
        switch_on(&conn, 2).unwrap();
        assert!(is_on(&conn).unwrap());
        match admit(&conn, 9) {
            Err(SyncError::Refused(r)) => assert_eq!(r, UPDATE_FOR_VERSIONS),
            other => panic!("expected a refusal, got {other:?}"),
        }
        admit(&conn, VERSIONS_MINOR).unwrap();
    }

    #[test]
    fn a_device_remembers_versions_until_it_leaves() {
        let conn = db();
        assert!(!seen(&conn).unwrap());
        mark_seen(&conn, 1).unwrap();
        assert!(seen(&conn).unwrap());
        assert!(dn_store::chat::versions_on(&conn).unwrap());
        forget_seen(&conn).unwrap();
        assert!(!seen(&conn).unwrap());
    }
}
