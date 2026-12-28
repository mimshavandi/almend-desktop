// SPDX-License-Identifier: Elastic-2.0
//! What a chat shows about message versions (dn-sync.md §6.3.1): whether this device keeps
//! them, the devices to update before they turn on, and messages continued on two devices at
//! once. The chat screen reads it with or without a Node; with no Node paired it is just "on".

use dn_sync::link;
use serde::Serialize;

/// A canonical message id (lowercase hyphenated UUID) and nothing else.
fn parse_id(s: &str) -> Option<dn_core::Id> {
    let id: dn_core::Id = serde_json::from_value(serde_json::Value::String(s.into())).ok()?;
    (id.to_string() == s).then_some(id)
}

/// A device the group waits for before message versions turn on: it was last seen below
/// protocol minor 10.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BehindDevice {
    /// Its device id (hex), for Remove.
    pub id: String,
    /// As versions notices show it (`crate::versions::shown_name`).
    pub name: String,
    /// It can be removed from the group: any member but the Node.
    pub removable: bool,
}

/// A message continued on two or more devices at the same time: the versions that continue
/// it, and those devices' names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatFork {
    pub messages: Vec<dn_core::Id>,
    pub devices: Vec<String>,
}

/// What a chat shows about message versions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ChatVersions {
    /// Edit keeps versions on this device.
    pub on: bool,
    /// The most versions a message keeps.
    pub max: usize,
    /// With versions off: the devices to update before they turn on, by name. Empty before
    /// the first sync, and with no Node.
    pub behind: Vec<BehindDevice>,
    pub forks: Vec<ChatFork>,
}

/// The group's chain as this device holds it, if a Node is paired.
fn chain(db: &rusqlite::Connection) -> Result<Option<crate::membership::Chain>, String> {
    let Some(l) = link::get(db).map_err(|e| e.to_string())? else {
        return Ok(None);
    };
    crate::membership::load(db, &l.node.keys).map_err(|e| e.to_string())
}

/// The members last seen below minor 10, by name. This device is at this build's minor, so
/// it is never one of them.
pub fn behind(db: &rusqlite::Connection) -> Result<Vec<BehindDevice>, String> {
    let Some(chain) = chain(db)? else {
        return Ok(Vec::new());
    };
    let minors = crate::versions::group_minors(db).map_err(|e| e.to_string())?;
    if minors.is_empty() {
        return Ok(Vec::new());
    }
    let mut out: Vec<BehindDevice> = chain
        .current_members()
        .filter(|(id, _)| {
            minors.get(&id.to_hex()).copied().unwrap_or(0) < crate::versions::VERSIONS_MINOR
        })
        .map(|(id, m)| BehindDevice {
            id: id.to_hex(),
            name: crate::versions::shown_name(&m.name),
            removable: m.kind != dn_sync::devices::DeviceKind::Node,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

/// What the chat `conversation_id` shows about versions.
pub fn chat_versions(
    db: &rusqlite::Connection,
    conversation_id: dn_core::Id,
) -> Result<ChatVersions, String> {
    let store = |e: dn_store::StoreError| e.to_string();
    let on = dn_store::chat::versions_on(db).map_err(store)?;
    let behind = if on { Vec::new() } else { behind(db)? };
    let mut forks = Vec::new();
    let chat = conversation_id.to_string();
    let found = crate::versions::forks(db, &chat).map_err(|e| e.to_string())?;
    if !found.is_empty() {
        let chain = chain(db)?;
        for (after, devices) in found {
            // Versions deleted since (removed, expired or purged): the fork is forgotten.
            let held = dn_store::sync_rows::continuing(db, &chat, &after).map_err(store)?;
            if held.len() < 2 {
                crate::versions::forget_fork(db, &after).map_err(|e| e.to_string())?;
                continue;
            }
            let names: Vec<String> = devices
                .iter()
                .filter_map(|d| dn_sync::identity::DeviceId::from_hex(d))
                .filter_map(|d| {
                    chain
                        .as_ref()?
                        .member(d)
                        .map(|m| crate::versions::shown_name(&m.name))
                })
                .collect();
            if names.len() < devices.len() {
                tracing::warn!("a fork names a device this device doesn't know; not shown");
                continue;
            }
            let messages = held.iter().filter_map(|id| parse_id(id)).collect();
            forks.push(ChatFork {
                messages,
                devices: names,
            });
        }
    }
    Ok(ChatVersions {
        on,
        max: dn_store::chat::MAX_VERSIONS,
        behind,
        forks,
    })
}

/// Message versions with no Node paired: on, since no other device has to show them. With
/// a Node, sync turns them on once the group has them on (dn-sync.md §6.3.1).
pub fn versions_when_unpaired(db: &rusqlite::Connection) -> Result<(), String> {
    if link::get(db).map_err(|e| e.to_string())?.is_none() {
        dn_store::chat::turn_versions_on(db).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no Node paired, a chat's versions view is on, with nothing to update and no
    /// forks; with versions off and no sync yet, still nobody is named.
    #[test]
    fn a_chat_without_a_node_names_no_device() {
        let db =
            dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", dn_sync::migrations())])
                .unwrap();
        let c = dn_store::chat::create_conversation(&db, "Plans").unwrap();
        dn_store::chat::set_versions_on(&db, true).unwrap();
        let v = chat_versions(&db, c.id).unwrap();
        assert!(v.on);
        assert_eq!(v.max, dn_store::chat::MAX_VERSIONS);
        assert!(v.behind.is_empty() && v.forks.is_empty());
        dn_store::chat::set_versions_on(&db, false).unwrap();
        let v = chat_versions(&db, c.id).unwrap();
        assert!(!v.on && v.behind.is_empty());
    }
}
