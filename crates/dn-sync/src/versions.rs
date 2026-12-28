//! Message versions (dn-sync.md §6.3.1): what a device below minor 10 is refused, and the
//! rows free code keeps tidy (a chat deleted for good forgets its forks). The group's
//! switch-on and fork bookkeeping are in the commercial sync engine.

use crate::identity::DeviceId;
use crate::{Result, SyncError};
use rusqlite::{Connection, OptionalExtension, params};

/// The first protocol minor that keeps message versions.
pub const VERSIONS_MINOR: u16 = 10;

/// Why the Node refuses a device below minor 10 once versions are on.
pub const UPDATE_FOR_VERSIONS: &str = "update Almend on this device to sync: the other devices \
     in this group keep message versions, which this version can't show";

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

/// On the Node: refuses a device below minor 10 once versions are on.
pub fn admit(conn: &Connection, peer_minor: u16) -> Result<()> {
    if peer_minor < VERSIONS_MINOR && is_on(conn)? {
        return Err(SyncError::Refused(UPDATE_FOR_VERSIONS.into()));
    }
    Ok(())
}
