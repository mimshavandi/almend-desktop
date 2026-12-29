//! Message versions (dn-sync.md §6.3.1): the rows free code keeps tidy (a chat deleted for
//! good forgets its forks). The group's switch-on, the version gate and the fork bookkeeping
//! are in the commercial sync engine.

use crate::Result;
use rusqlite::Connection;

/// On devices: forgets the forks of chats deleted for good.
pub fn forget_chat_forks(conn: &Connection, chats: &[String]) -> Result<()> {
    for chat in chats {
        conn.execute("DELETE FROM sync_message_fork WHERE chat = ?1", [chat])?;
    }
    Ok(())
}
