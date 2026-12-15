//! On a client (the desktop app): the Node this device is paired with, kept in
//! `sync_node_link` with the Node's keys in `sync_devices`.

use crate::devices::{Device, DeviceKind, DeviceList};
use crate::identity::{DeviceId, PublicIdentity};
use crate::{Result, SyncError};
use rusqlite::{Connection, OptionalExtension, params};

/// The paired Node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeLink {
    pub node: Device,
    /// `host:port`, from the pairing link. None for a Node reached only through a Relay.
    pub address: Option<String>,
    /// The Relay's `https` address, when the Node was paired through one.
    pub relay_url: Option<String>,
    /// Unix milliseconds.
    pub paired_at: i64,
    pub last_reached_at: Option<i64>,
}

/// The paired Node, if any.
pub fn get(conn: &Connection) -> Result<Option<NodeLink>> {
    let row = conn
        .query_row(
            "SELECT node_id, address, relay_url, paired_at, last_reached_at FROM sync_node_link WHERE id = 1",
            [],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((node_id, address, relay_url, paired_at, last_reached_at)) = row else {
        return Ok(None);
    };
    let id = DeviceId::from_hex(&node_id).ok_or(SyncError::UnknownDevice)?;
    let node = DeviceList::get(conn, id)?.ok_or(SyncError::UnknownDevice)?;
    Ok(Some(NodeLink {
        node,
        address,
        relay_url,
        paired_at,
        last_reached_at,
    }))
}

/// When the pairing record was made (unix milliseconds), if there is one, **whether or not it
/// can be read**: [`get`] fails on a record whose Node's device entry is gone or whose id is
/// damaged, and the caller still has to know a record is there to clear or refuse on it.
pub fn recorded_at(conn: &Connection) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT paired_at FROM sync_node_link WHERE id = 1",
            [],
            |r| r.get(0),
        )
        .optional()?)
}

/// How to reach the Node: its direct address, its Relay, or both.
#[derive(Clone, Copy, Debug)]
pub struct Reach<'a> {
    pub address: Option<&'a str>,
    pub relay_url: Option<&'a str>,
}

/// Records the Node after it accepted this device. Refuses if one is already paired, or if
/// there is no way to reach it.
pub fn save(
    conn: &Connection,
    node: &PublicIdentity,
    name: &str,
    reach: Reach<'_>,
    now_ms: i64,
) -> Result<NodeLink> {
    if reach.address.is_none() && reach.relay_url.is_none() {
        return Err(SyncError::Store(
            "a Node needs an address or a Relay".into(),
        ));
    }
    let tx = conn.unchecked_transaction()?;
    if get(&tx)?.is_some() {
        return Err(SyncError::AlreadyPaired);
    }
    DeviceList::add(&tx, node, name, DeviceKind::Node, None, now_ms)?;
    tx.execute(
        "INSERT INTO sync_node_link (id, node_id, address, relay_url, paired_at, last_reached_at)
         VALUES (1, ?1, ?2, ?3, ?4, ?4)",
        params![node.id().to_hex(), reach.address, reach.relay_url, now_ms],
    )?;
    tx.commit()?;
    get(conn)?.ok_or(SyncError::UnknownDevice)
}

/// Notes that the Node answered, and its current name.
pub fn reached(conn: &Connection, name: &str, now_ms: i64) -> Result<()> {
    let Some(link) = get(conn)? else {
        return Err(SyncError::UnknownDevice);
    };
    if link.node.name != name.trim() {
        DeviceList::rename(conn, link.node.id, name)?;
    }
    conn.execute(
        "UPDATE sync_node_link SET last_reached_at = ?1 WHERE id = 1",
        [now_ms],
    )?;
    Ok(())
}

/// Forgets the Node and the devices this client knew from it (unpairing).
pub fn forget(conn: &Connection) -> Result<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM sync_node_link", [])?;
    tx.execute("DELETE FROM sync_devices", [])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::DeviceKeys;
    use dn_store::MigrationSet;

    #[test]
    fn a_client_keeps_one_node_and_can_forget_it() {
        let conn =
            dn_store::open_in_memory(&[MigrationSet::new("sync", crate::migrations())]).unwrap();
        assert_eq!(get(&conn).unwrap(), None);
        let node = DeviceKeys::generate().unwrap().public();
        let direct = Reach {
            address: Some("nas:7443"),
            relay_url: None,
        };
        let link = save(&conn, &node, "Node", direct, 5).unwrap();
        assert_eq!(link.address.as_deref(), Some("nas:7443"));
        assert_eq!(link.node.kind, DeviceKind::Node);
        let other = DeviceKeys::generate().unwrap().public();
        assert!(matches!(
            save(&conn, &other, "N2", direct, 6),
            Err(SyncError::AlreadyPaired)
        ));
        reached(&conn, "Home server", 9).unwrap();
        let link = get(&conn).unwrap().unwrap();
        assert_eq!(
            (link.node.name.as_str(), link.last_reached_at),
            ("Home server", Some(9))
        );
        forget(&conn).unwrap();
        assert_eq!(get(&conn).unwrap(), None);
        // The same Node can be paired again after forgetting it.
        save(&conn, &node, "Node", direct, 10).unwrap();
    }

    #[test]
    fn a_node_reached_only_through_a_relay_needs_no_address() {
        let conn =
            dn_store::open_in_memory(&[MigrationSet::new("sync", crate::migrations())]).unwrap();
        let node = DeviceKeys::generate().unwrap().public();
        let nothing = Reach {
            address: None,
            relay_url: None,
        };
        assert!(save(&conn, &node, "Node", nothing, 5).is_err());
        let relay_only = Reach {
            address: None,
            relay_url: Some("https://relay.example.net"),
        };
        let link = save(&conn, &node, "Node", relay_only, 5).unwrap();
        assert_eq!(link.address, None);
        assert_eq!(link.relay_url.as_deref(), Some("https://relay.example.net"));
    }

    #[test]
    fn a_link_saved_before_relays_keeps_its_address() {
        // The table as it was before the Relay column, with a row in it.
        let mut conn = rusqlite::Connection::open_in_memory().unwrap();
        let old: &[&str] = &[
            crate::devices::MIGRATION_DEVICES,
            crate::devices::MIGRATION_NODE_LINK,
        ];
        let node = DeviceKeys::generate().unwrap().public();
        {
            let tx = conn.transaction().unwrap();
            for m in old {
                tx.execute_batch(m).unwrap();
            }
            tx.commit().unwrap();
        }
        DeviceList::add(&conn, &node, "Node", DeviceKind::Node, None, 1).unwrap();
        conn.execute(
            "INSERT INTO sync_node_link (id, node_id, address, paired_at) VALUES (1, ?1, 'nas:7443', 1)",
            [node.id().to_hex()],
        )
        .unwrap();
        conn.execute_batch(crate::devices::MIGRATION_NODE_LINK_RELAY)
            .unwrap();
        let link = get(&conn).unwrap().unwrap();
        assert_eq!(link.address.as_deref(), Some("nas:7443"));
        assert_eq!(link.relay_url, None);
    }
}
