//! The device group's membership chain (docs/design/dn-sync.md §8).
//!
//! **The chain:**
//! - Membership is a list of events that the Node signs and chains by hash: each entry names
//!   the hash of the one before it. Every device keeps the whole chain and checks each
//!   entry's signature and link.
//! - Two entries naming the same previous entry (a **fork**) can only come from a misused
//!   Node key. The device stops and says so ([`SyncError::ForkedChain`]).
//! - Every entry carries the Node's **term** (ADR-0025 §3). The Node's role can move: a
//!   `Handover` (signed by the old Node) or a `Takeover` (signed by the new one) raises the
//!   term by one and names the new Node. [`role`] holds those entries, `SetRecovery` and
//!   their checks.
//!
//! **Group keys:**
//! - `Create` starts epoch 0.
//! - `Add` carries the current group key wrapped to the new device.
//! - `Remove` names the last change accepted from the removed device. It's always followed
//!   by `Rotate`, which carries a new key wrapped to each remaining device.
//! - Keys are wrapped with HPKE base mode (RFC 9180: X25519, HKDF-SHA256, AES-256-GCM), with
//!   the group and epoch in the HPKE `info` and the recipient's id as associated data.
//!
//! [`Chain::accepts`] is the rule the inbox applies to every change: its author was added,
//! and if removed, the change isn't after the last accepted one.

use crate::b64;
use crate::change::{Change, GroupId};
use crate::devices::DeviceKind;
use crate::envelope::GroupKey;
use crate::identity::{DeviceId, DeviceKeys, PublicIdentity};
use crate::{Result, SyncError};
use aws_lc_rs::digest::{SHA256, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

mod role;
pub use role::{Handover, SetRecovery, Takeover};

/// The chain format: version 2 adds `term` to every entry, `holder` and `recovery_key` to
/// `Create` and the events of ADR-0025 §3. Entries of version 1 are still read, as term 0
/// (see [`read_wire`]); a device on version 1 refuses version 2.
const CHAIN_VERSION: u32 = 2;
const WRAP_INFO: &[u8] = b"dn-sync v1 group key";
/// Most entries a chain may hold, to bound what a device keeps and checks.
const MAX_ENTRIES: usize = 100_000;

/// A group key wrapped to one device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wrapped {
    pub device: String,
    pub enc: String,
    pub ciphertext: String,
}

/// A device added to the group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddBody {
    pub keys: String,
    pub name: String,
    pub kind: String,
    pub approved_by: Option<String>,
    /// The current epoch and its key, wrapped to the new device.
    pub epoch: u32,
    pub key: Wrapped,
    /// Every earlier epoch's key, wrapped to the new device (index = epoch), so it can
    /// read the group's history.
    pub earlier: Vec<Wrapped>,
}

/// A device removed from the group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveBody {
    pub device: String,
    pub requested_by: String,
    /// The last change from it that is accepted.
    pub last_seq: u64,
}

/// A new group key, wrapped to each device that should have it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RotateBody {
    pub epoch: u32,
    pub keys: Vec<Wrapped>,
}

/// The group's keys up to the current epoch, wrapped to one device, as `Add` carries them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryKeys {
    pub epoch: u32,
    pub key: Wrapped,
    pub earlier: Vec<Wrapped>,
}

/// One membership event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Create {
        group: String,
        /// The Node's two public keys, Ed25519 then X25519.
        node: String,
        name: String,
        /// The device id of the computer that holds the role, or `null` for a standalone
        /// Node that has no device key (ADR-0025 §3).
        holder: Option<String>,
        /// The public half of the recovery code's key (ADR-0025 §4.7), or `null`.
        recovery_key: Option<String>,
    },
    Add(AddBody),
    Remove(RemoveBody),
    Rotate(RotateBody),
    Rename {
        device: String,
        name: String,
    },
    Handover(role::Handover),
    Takeover(Box<role::Takeover>),
    SetRecovery(role::SetRecovery),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryWire {
    v: u32,
    n: u64,
    prev: String,
    /// The Node's term when the entry was written (0 for the first Node).
    term: u64,
    event: Event,
}

/// Reads an entry's bytes. Version 1 entries have no `term`, and `Create` has no `holder` or
/// `recovery_key`: they are read as term 0 with both `null`. The second value says the entry
/// was version 1, which [`Chain::append`] only takes before any version 2 entry.
fn read_wire(bytes: &[u8]) -> Result<(EntryWire, bool)> {
    let bad = || SyncError::Protocol("unreadable chain entry");
    let mut value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| bad())?;
    let object = value.as_object_mut().ok_or_else(bad)?;
    let legacy = object.get("v").and_then(serde_json::Value::as_u64) == Some(1);
    if legacy {
        if object.contains_key("term") {
            return Err(bad());
        }
        object.insert("term".into(), 0.into());
        if let Some(event) = object.get_mut("event").and_then(|e| e.as_object_mut())
            && event.get("event").and_then(serde_json::Value::as_str) == Some("create")
        {
            if event.contains_key("holder") || event.contains_key("recovery_key") {
                return Err(bad());
            }
            event.insert("holder".into(), serde_json::Value::Null);
            event.insert("recovery_key".into(), serde_json::Value::Null);
        }
    }
    let wire = serde_json::from_value(value).map_err(|_| bad())?;
    Ok((wire, legacy))
}

/// One signed entry, as it travels and is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The exact signed bytes.
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

impl Entry {
    fn hash(&self) -> [u8; 32] {
        let mut input = self.bytes.clone();
        input.extend_from_slice(&self.signature);
        let mut h = [0u8; 32];
        h.copy_from_slice(digest(&SHA256, &input).as_ref());
        h
    }
}

/// What the chain says about one device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub keys: PublicIdentity,
    pub name: String,
    pub kind: DeviceKind,
    /// `Some(last accepted seq)` once removed.
    pub removed: Option<u64>,
}

/// What a chain says now: the members, the Node of each term and the recovery key.
#[derive(Clone, Debug)]
struct State {
    /// The Node of the current term.
    node: PublicIdentity,
    /// Every term's Node, by term. A Node identity is used for one term only.
    nodes: Vec<PublicIdentity>,
    members: BTreeMap<DeviceId, Member>,
    epoch: u32,
    term: u64,
    /// The computer that holds the role; `None` for a standalone Node.
    holder: Option<DeviceId>,
    /// The public key of the recovery code, if there is one.
    recovery_key: Option<[u8; 32]>,
    /// A `Handover` was written and the group key isn't rotated yet: the next entry is the
    /// `Rotate` that leaves the old Node out.
    must_rotate: bool,
    /// Version 1 entries are still allowed: no version 2 entry has been applied.
    legacy_ok: bool,
}

/// A checked membership chain.
#[derive(Clone, Debug)]
pub struct Chain {
    entries: Vec<Entry>,
    hashes: Vec<[u8; 32]>,
    group: GroupId,
    st: State,
}

fn parse_identity(text: &str) -> Result<PublicIdentity> {
    let b = b64::decode_array::<64>(text).ok_or(SyncError::Protocol("bad device keys"))?;
    Ok(PublicIdentity::from_bytes(&b))
}

fn parse_kind(text: &str) -> Result<DeviceKind> {
    match text {
        "desktop" => Ok(DeviceKind::Desktop),
        "phone" => Ok(DeviceKind::Phone),
        "node" => Ok(DeviceKind::Node),
        _ => Err(SyncError::Protocol("bad device kind")),
    }
}

fn device(text: &str) -> Result<DeviceId> {
    DeviceId::from_hex(text).ok_or(SyncError::Protocol("bad device id"))
}

fn wrap_info(group: &GroupId, epoch: u32) -> Vec<u8> {
    let mut info = WRAP_INFO.to_vec();
    info.extend_from_slice(&group.0);
    info.extend_from_slice(&epoch.to_be_bytes());
    info
}

/// Wraps `key` (of `epoch`) to `to` with HPKE.
fn wrap(group: &GroupId, key: &GroupKey, to: &PublicIdentity) -> Result<Wrapped> {
    let id = to.id();
    let sealed = crate::seal::seal_to_device(to, &wrap_info(group, key.epoch), &id.0, key.bytes())?;
    Ok(Wrapped {
        device: id.to_hex(),
        enc: b64::encode(&sealed.enc),
        ciphertext: b64::encode(&sealed.ciphertext),
    })
}

/// Unwraps a key wrapped to `me`.
fn unwrap(group: &GroupId, epoch: u32, w: &Wrapped, me: &DeviceKeys) -> Result<GroupKey> {
    if device(&w.device)? != me.id() {
        return Err(SyncError::Protocol("that key isn't wrapped to this device"));
    }
    let sealed = crate::seal::Sealed {
        enc: b64::decode(&w.enc).ok_or(SyncError::Protocol("bad wrapped key"))?,
        ciphertext: b64::decode(&w.ciphertext).ok_or(SyncError::Protocol("bad wrapped key"))?,
    };
    let plain = crate::seal::open_from(me, &wrap_info(group, epoch), &me.id().0, &sealed)?;
    let bytes: [u8; 32] = plain
        .as_slice()
        .try_into()
        .map_err(|_| SyncError::Protocol("bad wrapped key"))?;
    Ok(GroupKey::from_bytes(epoch, &bytes))
}

impl Chain {
    /// Checks a whole chain from its first entry. `node` is the Node that started the chain,
    /// the one this device pinned when it paired (from the pairing link): a chain started by
    /// any other key is refused, so a whole chain made up elsewhere can't take over. Later
    /// terms' Nodes come from the chain itself ([`Chain::node`]).
    pub fn from_entries(entries: &[Entry], expected: &PublicIdentity) -> Result<Self> {
        let first = entries.first().ok_or(SyncError::Protocol("empty chain"))?;
        let (wire, _) = read_wire(&first.bytes)?;
        let Event::Create {
            group,
            node,
            holder,
            recovery_key,
            name: _,
        } = &wire.event
        else {
            return Err(SyncError::Protocol("a chain starts with Create"));
        };
        if !matches!(wire.v, 1 | CHAIN_VERSION)
            || wire.n != 0
            || !wire.prev.is_empty()
            || wire.term != 0
        {
            return Err(SyncError::Protocol("bad first chain entry"));
        }
        let created_by = parse_identity(node)?;
        if created_by != *expected {
            return Err(SyncError::NodeKeyMismatch);
        }
        let node = created_by;
        node.verify(&first.bytes, &first.signature)?;
        let group =
            GroupId(b64::decode_array::<16>(group).ok_or(SyncError::Protocol("bad group id"))?);
        let holder = holder.as_deref().map(device).transpose()?;
        let recovery_key = recovery_key
            .as_deref()
            .map(role::parse_recovery_key)
            .transpose()?;
        let mut chain = Self {
            entries: Vec::new(),
            hashes: Vec::new(),
            group,
            st: State {
                node,
                nodes: vec![node],
                members: BTreeMap::new(),
                epoch: 0,
                term: 0,
                holder,
                recovery_key,
                must_rotate: false,
                legacy_ok: true,
            },
        };
        for entry in entries {
            chain.append(entry.clone())?;
        }
        Ok(chain)
    }

    /// Adds the next entry. An entry already held is a no-op; a different entry at a
    /// position already held is a fork. The entry is checked against the Node of its term:
    /// the current Node for every entry but a `Takeover`, which the new Node signs, and the
    /// chain is left as it was if any check fails.
    pub fn append(&mut self, entry: Entry) -> Result<()> {
        let (wire, legacy) = read_wire(&entry.bytes)?;
        if !matches!(wire.v, 1 | CHAIN_VERSION) {
            return Err(SyncError::Protocol("unknown chain version"));
        }
        let n = usize::try_from(wire.n).map_err(|_| SyncError::Protocol("bad chain index"))?;
        let signer = match &wire.event {
            Event::Takeover(t) => parse_identity(&t.new_node)?,
            _ => self.st.node,
        };
        if n < self.entries.len() {
            // An entry already held was checked when it was added, against the Node of its
            // own term; only a different one at that place is news.
            return if self.entries[n] == entry {
                Ok(())
            } else {
                Err(self.conflict(n, entry))
            };
        }
        signer.verify(&entry.bytes, &entry.signature)?;
        if n != self.entries.len() || n >= MAX_ENTRIES {
            return Err(SyncError::Protocol("chain entry out of order"));
        }
        let prev = self.head_hash_text();
        if wire.prev != prev {
            return Err(SyncError::ForkedChain);
        }
        if legacy
            && (!self.st.legacy_ok
                || matches!(
                    wire.event,
                    Event::Handover(_) | Event::Takeover(_) | Event::SetRecovery(_)
                ))
        {
            return Err(SyncError::Protocol(
                "a version 1 entry has no handover, takeover or recovery change and can't follow a version 2 entry",
            ));
        }
        let hash = entry.hash();
        let before = self.st.clone();
        match self.apply(&wire, &prev, &hash) {
            Ok(()) => {
                self.st.legacy_ok &= legacy;
                self.hashes.push(hash);
                self.entries.push(entry);
                Ok(())
            }
            Err(e) => {
                self.st = before;
                Err(e)
            }
        }
    }

    /// What a different entry at the held position `n` is. It is a **fork** only if it would
    /// have been accepted at that place: it follows entry `n - 1` and passes every check
    /// against the chain as it stood there, including the signature of the Node of its own
    /// term. Anything else is junk, refused as such, so nobody without a Node key can make a
    /// device stop with [`SyncError::ForkedChain`].
    fn conflict(&self, n: usize, entry: Entry) -> SyncError {
        if n == 0 {
            return match self.st.nodes[0].verify(&entry.bytes, &entry.signature) {
                Ok(()) => SyncError::ForkedChain,
                Err(e) => e,
            };
        }
        let mut before = match Chain::from_entries(&self.entries[..n], &self.st.nodes[0]) {
            Ok(chain) => chain,
            Err(e) => return e,
        };
        match before.append(entry) {
            Ok(()) => SyncError::ForkedChain,
            Err(SyncError::ForkedChain) => {
                SyncError::Protocol("an entry that doesn't follow the one before it")
            }
            Err(e) => e,
        }
    }

    /// The hash of the last entry as written in `prev` and `based_on`; empty for none.
    fn head_hash_text(&self) -> String {
        self.hashes
            .last()
            .map(|h| b64::encode(h))
            .unwrap_or_default()
    }

    fn apply(&mut self, wire: &EntryWire, prev: &str, _hash: &[u8; 32]) -> Result<()> {
        let first = wire.n == 0;
        let in_term = |st: &State| {
            if wire.term == st.term {
                Ok(())
            } else {
                Err(SyncError::Protocol("an entry names another Node term"))
            }
        };
        // A `Takeover` rotates the key itself, so a new Node that is lost before it rotated
        // doesn't leave the group stuck.
        if self.st.must_rotate && !matches!(wire.event, Event::Rotate(_) | Event::Takeover(_)) {
            return Err(SyncError::Protocol(
                "a handover is followed by a rotation that leaves the old Node out",
            ));
        }
        match &wire.event {
            Event::Create { node, name, .. } => {
                if !first {
                    return Err(SyncError::Protocol("Create only starts a chain"));
                }
                let keys = parse_identity(node)?;
                self.st.members.insert(
                    keys.id(),
                    Member {
                        keys,
                        name: name.clone(),
                        kind: DeviceKind::Node,
                        removed: None,
                    },
                );
            }
            _ if first => return Err(SyncError::Protocol("a chain starts with Create")),
            Event::Add(add) => {
                in_term(&self.st)?;
                self.add_member(add)?;
            }
            Event::Remove(r) => {
                in_term(&self.st)?;
                let id = device(&r.device)?;
                if id == self.st.node.id() {
                    return Err(SyncError::Protocol("the Node can't be removed"));
                }
                if Some(id) == self.st.holder {
                    return Err(SyncError::Protocol(
                        "the computer that holds the Node can't be removed; hand the Node over first",
                    ));
                }
                self.remove_member(id, r.last_seq)?;
            }
            Event::Rotate(r) => {
                in_term(&self.st)?;
                self.check_rotate(r)?;
                self.st.epoch = r.epoch;
                self.st.must_rotate = false;
            }
            Event::Rename { device: d, name } => {
                in_term(&self.st)?;
                let m = self
                    .st
                    .members
                    .get_mut(&device(d)?)
                    .ok_or(SyncError::UnknownDevice)?;
                name.clone_into(&mut m.name);
            }
            Event::Handover(h) => self.apply_handover(wire.term, prev, h)?,
            Event::Takeover(t) => self.apply_takeover(wire.term, prev, t)?,
            Event::SetRecovery(s) => {
                in_term(&self.st)?;
                self.apply_set_recovery(prev, s)?;
            }
        }
        Ok(())
    }

    /// Adds a device with the current key and every earlier epoch's.
    fn add_member(&mut self, add: &AddBody) -> Result<()> {
        let keys = parse_identity(&add.keys)?;
        self.check_new_keys(&keys)?;
        self.check_history(add.epoch, &add.key, &add.earlier, &keys)?;
        self.st.members.insert(
            keys.id(),
            Member {
                keys,
                name: add.name.clone(),
                kind: parse_kind(&add.kind)?,
                removed: None,
            },
        );
        Ok(())
    }

    /// `keys` aren't a member's (nor a Node's of any term, nor share an Ed25519 key with one).
    fn check_new_keys(&self, keys: &PublicIdentity) -> Result<()> {
        if self.st.members.contains_key(&keys.id())
            || self
                .st
                .members
                .values()
                .any(|m| m.keys.ed25519 == keys.ed25519)
            || self.st.nodes.iter().any(|n| n.ed25519 == keys.ed25519)
        {
            return Err(SyncError::AlreadyPaired);
        }
        Ok(())
    }

    /// The current key and every earlier epoch's, all wrapped to `to`.
    fn check_history(
        &self,
        epoch: u32,
        key: &Wrapped,
        earlier: &[Wrapped],
        to: &PublicIdentity,
    ) -> Result<()> {
        if epoch != self.st.epoch || device(&key.device)? != to.id() {
            return Err(SyncError::Protocol(
                "Add must carry the current key for that device",
            ));
        }
        if earlier.len() != self.st.epoch as usize || earlier.iter().any(|w| w.device != key.device)
        {
            return Err(SyncError::Protocol(
                "Add must carry every earlier epoch's key for that device",
            ));
        }
        Ok(())
    }

    /// Marks a member removed after its change `last_seq`.
    fn remove_member(&mut self, id: DeviceId, last_seq: u64) -> Result<()> {
        let m = self
            .st
            .members
            .get_mut(&id)
            .ok_or(SyncError::UnknownDevice)?;
        if m.removed.is_some() {
            return Err(SyncError::Removed);
        }
        m.removed = Some(last_seq);
        Ok(())
    }

    /// A rotation covers exactly the current members, and nobody else.
    fn check_rotate(&self, r: &RotateBody) -> Result<()> {
        if r.epoch != self.st.epoch + 1 {
            return Err(SyncError::Protocol("epochs go up by one"));
        }
        let mut want: Vec<String> = self
            .st
            .members
            .iter()
            .filter(|(_, m)| m.removed.is_none())
            .map(|(id, _)| id.to_hex())
            .collect();
        let mut got: Vec<String> = r.keys.iter().map(|w| w.device.clone()).collect();
        want.sort();
        got.sort();
        if want != got {
            return Err(SyncError::Protocol(
                "a rotation must cover exactly the members",
            ));
        }
        Ok(())
    }

    pub fn group(&self) -> GroupId {
        self.group
    }

    pub fn epoch(&self) -> u32 {
        self.st.epoch
    }

    /// The Node of the current term.
    pub fn node(&self) -> PublicIdentity {
        self.st.node
    }

    /// How many times the role has moved; 0 for the first Node.
    pub fn term(&self) -> u64 {
        self.st.term
    }

    /// The Node of `term`, if the chain has reached it.
    pub fn node_at(&self, term: u64) -> Option<PublicIdentity> {
        self.st.nodes.get(usize::try_from(term).ok()?).copied()
    }

    /// The device id of the computer that holds the Node role, or `None` for a standalone
    /// Node without a device key.
    pub fn holder(&self) -> Option<DeviceId> {
        self.st.holder
    }

    /// The public key of the recovery code now in force.
    pub fn recovery_key(&self) -> Option<[u8; 32]> {
        self.st.recovery_key
    }

    /// The hash of the last entry (what `based_on` names).
    pub fn head(&self) -> Option<[u8; 32]> {
        self.hashes.last().copied()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn member(&self, id: DeviceId) -> Option<&Member> {
        self.st.members.get(&id)
    }

    /// The devices that are members now (not removed), the Node included.
    pub fn current_members(&self) -> impl Iterator<Item = (DeviceId, &Member)> {
        self.st
            .members
            .iter()
            .filter(|(_, m)| m.removed.is_none())
            .map(|(d, m)| (*d, m))
    }

    /// The key of an author for checking a signature: any device ever added (a removed
    /// one's earlier changes still verify; [`Chain::accepts`] decides the rest).
    pub fn author_key(&self, author: DeviceId) -> Result<PublicIdentity> {
        self.st
            .members
            .get(&author)
            .map(|m| m.keys)
            .ok_or(SyncError::UnknownDevice)
    }

    /// Whether a change from its author is accepted: the author was added, and if it was
    /// removed, this change isn't after the last one accepted from it (§8.2).
    pub fn accepts(&self, change: &Change) -> Result<()> {
        if change.group != self.group {
            return Err(SyncError::Protocol("a change from another group"));
        }
        let m = self
            .st
            .members
            .get(&change.author)
            .ok_or(SyncError::UnknownDevice)?;
        match m.removed {
            Some(last) if change.seq > last => Err(SyncError::Removed),
            _ => Ok(()),
        }
    }

    /// This device's group key for `epoch`, from the entry that gave it to this device.
    pub fn key_for(&self, me: &DeviceKeys, epoch: u32) -> Result<GroupKey> {
        let my = me.id().to_hex();
        for entry in &self.entries {
            let (wire, _) = read_wire(&entry.bytes)?;
            // An `Add` and the history a new Node gets carry the current key and every
            // earlier epoch's; a `Rotate` carries the next one.
            let mut histories = Vec::new();
            match &wire.event {
                Event::Add(a) => histories.push((a.epoch, &a.key, &a.earlier)),
                Event::Handover(h) => {
                    let k = &h.history_keys;
                    histories.push((k.epoch, &k.key, &k.earlier));
                }
                Event::Takeover(t) => {
                    let k = &t.history_keys;
                    histories.push((k.epoch, &k.key, &k.earlier));
                    histories.extend(t.adds.iter().map(|a| (a.epoch, &a.key, &a.earlier)));
                }
                _ => {}
            }
            for (e, key, earlier) in histories {
                if key.device == my && e >= epoch {
                    let w = if e == epoch {
                        key
                    } else {
                        &earlier[epoch as usize]
                    };
                    return unwrap(&self.group, epoch, w, me);
                }
            }
            let rotation = match &wire.event {
                Event::Rotate(r) => Some(r),
                Event::Takeover(t) => Some(&t.rotate),
                _ => None,
            };
            if let Some(r) = rotation
                && r.epoch == epoch
                && let Some(w) = r.keys.iter().find(|w| w.device == my)
            {
                return unwrap(&self.group, epoch, w, me);
            }
        }
        Err(SyncError::Protocol("this device has no key for that epoch"))
    }
}

/// The Node's side: writes and signs entries.
pub struct NodeChain {
    chain: Chain,
    /// The current group key (the Node keeps every epoch's key in its secret store).
    key: GroupKey,
}

impl NodeChain {
    /// Writes and signs the next entry, as `signer`: the current Node, or for a `Takeover`
    /// the new one.
    fn sign(&self, signer: &DeviceKeys, event: Event) -> Result<Entry> {
        let bytes = serde_json::to_vec(&EntryWire {
            v: CHAIN_VERSION,
            n: self.chain.entries.len() as u64,
            prev: self.chain.head_hash_text(),
            term: match &event {
                Event::Handover(_) | Event::Takeover(_) => self.chain.st.term + 1,
                _ => self.chain.st.term,
            },
            event,
        })
        .map_err(|_| SyncError::Protocol("encode chain entry"))?;
        Ok(Entry {
            signature: signer.sign(&bytes),
            bytes,
        })
    }

    /// A new group with the Node as its first member, and epoch 0's key. It has no holder
    /// and no recovery code; see [`NodeChain::create_with`].
    pub fn create(node: &DeviceKeys, name: &str) -> Result<Self> {
        Self::create_with(node, name, None, None)
    }

    /// A new group whose Node is held by the computer `holder` (ADR-0025 §3) and whose
    /// recovery code has the public key `recovery_key` (§4.7).
    pub fn create_with(
        node: &DeviceKeys,
        name: &str,
        holder: Option<DeviceId>,
        recovery_key: Option<[u8; 32]>,
    ) -> Result<Self> {
        let group = GroupId::random()?;
        let event = Event::Create {
            group: b64::encode(&group.0),
            node: b64::encode(&node.public().to_bytes()),
            name: name.to_owned(),
            holder: holder.map(|d| d.to_hex()),
            recovery_key: recovery_key.map(|k| b64::encode(&k)),
        };
        let bytes = serde_json::to_vec(&EntryWire {
            v: CHAIN_VERSION,
            n: 0,
            prev: String::new(),
            term: 0,
            event,
        })
        .map_err(|_| SyncError::Protocol("encode chain entry"))?;
        let entry = Entry {
            signature: node.sign(&bytes),
            bytes,
        };
        Ok(Self {
            chain: Chain::from_entries(&[entry], &node.public())?,
            key: GroupKey::generate(0)?,
        })
    }

    /// A Node's chain as loaded, with its current group key.
    pub fn from_parts(chain: Chain, key: GroupKey) -> Result<Self> {
        if key.epoch != chain.epoch() {
            return Err(SyncError::Protocol(
                "the group key isn't the chain's current epoch",
            ));
        }
        Ok(Self { chain, key })
    }

    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    pub fn key(&self) -> &GroupKey {
        &self.key
    }

    pub(crate) fn key_bytes(&self) -> &[u8; 32] {
        self.key.bytes()
    }

    fn push(&mut self, node: &DeviceKeys, event: Event) -> Result<Entry> {
        let entry = self.sign(node, event)?;
        self.chain.append(entry.clone())?;
        Ok(entry)
    }

    /// Adds a paired device, giving it the current key.
    pub fn add(
        &mut self,
        node: &DeviceKeys,
        keys: &PublicIdentity,
        name: &str,
        kind: DeviceKind,
        approved_by: Option<DeviceId>,
        earlier_keys: &[GroupKey],
    ) -> Result<Entry> {
        let (key, earlier) = self.history_for(keys, earlier_keys)?;
        self.push(
            node,
            Event::Add(AddBody {
                keys: b64::encode(&keys.to_bytes()),
                name: name.to_owned(),
                kind: crate::transport::kind_name(kind).to_owned(),
                approved_by: approved_by.map(|d| d.to_hex()),
                epoch: self.key.epoch,
                key,
                earlier,
            }),
        )
    }

    /// Removes a device and rotates the key: two entries. Changes from it after `last_seq`
    /// are refused from now on, and the new key isn't wrapped to it.
    pub fn remove(
        &mut self,
        node: &DeviceKeys,
        device: DeviceId,
        requested_by: DeviceId,
        last_seq: u64,
    ) -> Result<[Entry; 2]> {
        let removed = self.push(
            node,
            Event::Remove(RemoveBody {
                device: device.to_hex(),
                requested_by: requested_by.to_hex(),
                last_seq,
            }),
        )?;
        let rotated = self.rotate(node)?;
        Ok([removed, rotated])
    }

    /// A new group key for the members now, as the Node of this term (`node`).
    pub fn rotate(&mut self, node: &DeviceKeys) -> Result<Entry> {
        let next = GroupKey::generate(self.key.epoch + 1)?;
        let mut keys = Vec::new();
        for m in self
            .chain
            .st
            .members
            .values()
            .filter(|m| m.removed.is_none())
        {
            keys.push(wrap(&self.chain.group, &next, &m.keys)?);
        }
        let rotated = self.push(
            node,
            Event::Rotate(RotateBody {
                epoch: next.epoch,
                keys,
            }),
        )?;
        self.key = next;
        Ok(rotated)
    }
}

pub(crate) const MIGRATION: &str = "
-- The membership chain as the Node signed it, in order (docs/design/dn-sync.md §8.2).
CREATE TABLE sync_membership (
    n         INTEGER PRIMARY KEY NOT NULL,
    bytes     BLOB    NOT NULL,
    signature BLOB    NOT NULL CHECK (length(signature) = 64)
);
";

/// Stores the entries of `chain` not stored yet. Entries are append-only.
///
/// Runs in a savepoint, so it joins the caller's transaction when there is one.
pub fn save(conn: &rusqlite::Connection, chain: &Chain) -> Result<()> {
    let sp = dn_store::savepoint(conn, "sync_membership_save")?;
    match save_entries(conn, chain) {
        Ok(()) => {
            sp.release()?;
            Ok(())
        }
        Err(e) => {
            if let Err(re) = sp.rollback() {
                eprintln!("membership save: rolling back failed: {re}");
            }
            Err(e)
        }
    }
}

fn save_entries(tx: &rusqlite::Connection, chain: &Chain) -> Result<()> {
    let mut stmt = tx.prepare("SELECT n, bytes, signature FROM sync_membership ORDER BY n")?;
    let stored = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    // What's stored must be the start of this chain; anything else is refused, not overwritten.
    for (i, (n, bytes, sig)) in stored.iter().enumerate() {
        let same = chain.entries().get(i).is_some_and(|e| {
            *n == i as i64 && e.bytes == *bytes && e.signature.as_slice() == sig.as_slice()
        });
        if !same {
            return Err(SyncError::ForkedChain);
        }
    }
    for (n, e) in chain.entries().iter().enumerate().skip(stored.len()) {
        tx.execute(
            "INSERT INTO sync_membership (n, bytes, signature) VALUES (?1, ?2, ?3)",
            rusqlite::params![n as i64, e.bytes, e.signature.as_slice()],
        )?;
    }
    Ok(())
}

/// A column read as a blob; `None` when the stored value is another type (text, a number,
/// NULL), which a damaged database can hold. The caller treats it as an unreadable entry.
fn blob(r: &rusqlite::Row<'_>, i: usize) -> rusqlite::Result<Option<Vec<u8>>> {
    Ok(r.get_ref(i)?.as_blob().ok().map(<[u8]>::to_vec))
}

/// Loads and checks the stored chain, if any, against the paired Node's key.
pub fn load(conn: &rusqlite::Connection, node: &PublicIdentity) -> Result<Option<Chain>> {
    let mut stmt = conn.prepare("SELECT bytes, signature FROM sync_membership ORDER BY n")?;
    let rows = stmt.query_map([], |r| Ok((blob(r, 0)?, blob(r, 1)?)))?;
    let mut entries = Vec::new();
    for row in rows {
        let (Some(bytes), Some(sig)) = row? else {
            return Err(SyncError::Protocol("damaged membership entry"));
        };
        let signature: [u8; 64] = sig
            .try_into()
            .map_err(|_| SyncError::Protocol("damaged membership entry"))?;
        entries.push(Entry { bytes, signature });
    }
    if entries.is_empty() {
        return Ok(None);
    }
    Chain::from_entries(&entries, node).map(Some)
}

/// The group of the stored chain and the highest epoch its keys can have, read WITHOUT
/// checking the chain against a Node (no signatures, no replay). For a device whose pairing
/// record can't be read, so there is no Node key to check against: it names the group keys
/// to delete, and nothing else. An entry added is at most one epoch, so the entry count
/// bounds the epoch; naming too many epochs only deletes keys that don't exist. `None`
/// when no chain is stored; `Protocol` when the first entry can't be read (including a
/// value of the wrong type).
pub fn stored_group(conn: &rusqlite::Connection) -> Result<Option<(GroupId, u32)>> {
    let mut stmt = conn.prepare("SELECT bytes FROM sync_membership ORDER BY n")?;
    let rows = stmt
        .query_map([], |r| blob(r, 0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let Some(first) = rows.first() else {
        return Ok(None);
    };
    let first = first
        .as_deref()
        .ok_or(SyncError::Protocol("damaged membership entry"))?;
    let (wire, _) = read_wire(first)?;
    let Event::Create { group, .. } = &wire.event else {
        return Err(SyncError::Protocol("a chain starts with Create"));
    };
    let group = GroupId(b64::decode_array::<16>(group).ok_or(SyncError::Protocol("bad group id"))?);
    let top = u32::try_from(rows.len()).map_err(|_| SyncError::Protocol("chain too long"))?;
    Ok(Some((group, top)))
}

/// The secret-store id of a group key: `device/group.<group>.<epoch>`. Group keys live in
/// the device's secret store, never in SQLite or logs (§8.3).
fn key_id(group: &GroupId, epoch: u32) -> dn_secrets::SecretId {
    dn_secrets::SecretId::device(format!("group.{}.{epoch}", b64::encode(&group.0)))
}

/// Keeps a group key in the secret store.
pub fn store_key(
    store: &dyn dn_secrets::SecretStore,
    group: &GroupId,
    key: &GroupKey,
) -> Result<()> {
    let text = Zeroizing::new(b64::encode(key.bytes()));
    store.set(
        &key_id(group, key.epoch),
        &dn_secrets::Secret::new(text.as_str()),
    )?;
    Ok(())
}

/// A group key from the secret store. A store that fails is an error (#200 shows it); a
/// missing key is `None` (the device unwraps it from the chain again).
pub fn load_key(
    store: &dyn dn_secrets::SecretStore,
    group: &GroupId,
    epoch: u32,
) -> Result<Option<GroupKey>> {
    let Some(secret) = store.get(&key_id(group, epoch))? else {
        return Ok(None);
    };
    let bytes = Zeroizing::new(
        b64::decode_array::<32>(secret.expose()).ok_or(SyncError::DamagedKeys("group key"))?,
    );
    Ok(Some(GroupKey::from_bytes(epoch, &bytes)))
}

/// Deletes an old epoch's key once no envelope sealed with it is kept (§8.3).
pub fn delete_key(store: &dyn dn_secrets::SecretStore, group: &GroupId, epoch: u32) -> Result<()> {
    store.delete(&key_id(group, epoch))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::{Op, Vector};
    use crate::envelope::{open, seal};
    use crate::hlc::Hlc;

    fn change(chain: &Chain, author: &DeviceKeys, seq: u64, epoch: u32) -> Change {
        let mut deps = Vector::default();
        deps.set(author.id(), seq - 1);
        Change {
            group: chain.group(),
            epoch,
            author: author.id(),
            seq,
            deps,
            hlc: Hlc::from_parts(1_000 + seq, 0),
            ops: vec![Op::Purge {
                collection: "chat".into(),
                id: format!("c{seq}"),
            }],
        }
    }

    struct Group {
        node: DeviceKeys,
        nc: NodeChain,
        laptop: DeviceKeys,
        phone: DeviceKeys,
    }

    fn group() -> Group {
        let node = DeviceKeys::generate().unwrap();
        let mut nc = NodeChain::create(&node, "Home server").unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        let phone = DeviceKeys::generate().unwrap();
        nc.add(
            &node,
            &laptop.public(),
            "Laptop",
            DeviceKind::Desktop,
            Some(node.id()),
            &[],
        )
        .unwrap();
        nc.add(
            &node,
            &phone.public(),
            "Work phone",
            DeviceKind::Phone,
            Some(node.id()),
            &[],
        )
        .unwrap();
        Group {
            node,
            nc,
            laptop,
            phone,
        }
    }

    #[test]
    fn every_device_checks_the_chain_and_gets_the_groups_key() {
        let g = group();
        let copy = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        assert_eq!(copy.group(), g.nc.chain().group());
        assert_eq!(copy.member(g.phone.id()).unwrap().name, "Work phone");
        let k_laptop = copy.key_for(&g.laptop, 0).unwrap();
        let k_phone = copy.key_for(&g.phone, 0).unwrap();
        assert_eq!(k_laptop.bytes(), g.nc.key().bytes());
        assert_eq!(k_phone.bytes(), g.nc.key().bytes());
        // A device that isn't in the group gets nothing.
        let stranger = DeviceKeys::generate().unwrap();
        assert!(copy.key_for(&stranger, 0).is_err());
    }

    #[test]
    fn a_removed_device_is_refused_after_its_last_change_and_cant_read_the_new_epoch() {
        let mut g = group();
        let before = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        let old_key = before.key_for(&g.phone, 0).unwrap();
        g.nc.remove(&g.node, g.phone.id(), g.laptop.id(), 3)
            .unwrap();
        let chain = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        assert_eq!(chain.epoch(), 1);
        // Its changes up to #3 still count; #4 on is refused, through any route.
        assert!(chain.accepts(&change(&chain, &g.phone, 3, 0)).is_ok());
        assert!(matches!(
            chain.accepts(&change(&chain, &g.phone, 4, 0)),
            Err(SyncError::Removed)
        ));
        // The new key goes to the others only.
        assert!(chain.key_for(&g.phone, 1).is_err());
        let new_key = chain.key_for(&g.laptop, 1).unwrap();
        assert_eq!(new_key.bytes(), g.nc.key().bytes());
        // An envelope sealed in the new epoch can't be opened with the removed device's key.
        let c = change(&chain, &g.laptop, 1, 1);
        let env = seal(&c, &g.laptop, &new_key).unwrap();
        assert!(open(&env, &old_key, |_, _| Ok(g.laptop.public())).is_err());
        assert!(
            open(&env, &GroupKey::from_bytes(1, old_key.bytes()), |_, _| Ok(
                g.laptop.public()
            ))
            .is_err()
        );
    }

    #[test]
    fn an_old_epoch_envelope_from_a_member_still_in_flight_is_accepted() {
        let mut g = group();
        let chain0 = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        let k0 = chain0.key_for(&g.laptop, 0).unwrap();
        let in_flight = seal(&change(&chain0, &g.laptop, 1, 0), &g.laptop, &k0).unwrap();
        g.nc.remove(&g.node, g.phone.id(), g.node.id(), 0).unwrap();
        let chain = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        // The Node (or any member) still has epoch 0's key and the laptop is still a member.
        let k0_again = chain.key_for(&g.laptop, 0).unwrap();
        let opened = open(&in_flight, &k0_again, |a, _| chain.author_key(a)).unwrap();
        chain.accepts(&opened.change).unwrap();
    }

    #[test]
    fn a_device_added_after_a_rotation_gets_every_epochs_key() {
        let mut g = group();
        let k0 = GroupKey::from_bytes(0, g.nc.key().bytes());
        g.nc.remove(&g.node, g.phone.id(), g.node.id(), 0).unwrap();
        let tablet = DeviceKeys::generate().unwrap();
        // Without the earlier keys the Node refuses to add it.
        assert!(
            g.nc.add(
                &g.node,
                &tablet.public(),
                "Tablet",
                DeviceKind::Phone,
                None,
                &[]
            )
            .is_err()
        );
        g.nc.add(
            &g.node,
            &tablet.public(),
            "Tablet",
            DeviceKind::Phone,
            None,
            std::slice::from_ref(&k0),
        )
        .unwrap();
        let chain = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        assert_eq!(chain.key_for(&tablet, 0).unwrap().bytes(), k0.bytes());
        assert_eq!(
            chain.key_for(&tablet, 1).unwrap().bytes(),
            g.nc.key().bytes()
        );
        assert!(chain.key_for(&tablet, 2).is_err());
    }

    #[test]
    fn a_forked_chain_is_detected() {
        let g = group();
        let mut chain = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        // Two Node branches from the same point: one removes the phone, the other renames it.
        let mut a = NodeChain {
            chain: chain.clone(),
            key: GroupKey::from_bytes(0, g.nc.key().bytes()),
        };
        let mut b = NodeChain {
            chain: chain.clone(),
            key: GroupKey::from_bytes(0, g.nc.key().bytes()),
        };
        let [ra, _] = a.remove(&g.node, g.phone.id(), g.node.id(), 0).unwrap();
        let rb = b
            .push(
                &g.node,
                Event::Rename {
                    device: g.phone.id().to_hex(),
                    name: "Old phone".into(),
                },
            )
            .unwrap();
        chain.append(ra.clone()).unwrap();
        assert!(matches!(chain.append(rb), Err(SyncError::ForkedChain)));
        // The same entry again is fine.
        chain.append(ra).unwrap();
    }

    #[test]
    fn a_chain_started_by_another_node_is_refused() {
        let g = group();
        let other = DeviceKeys::generate().unwrap();
        let theirs = NodeChain::create(&other, "Not your Node").unwrap();
        assert!(matches!(
            Chain::from_entries(theirs.chain().entries(), &g.node.public()),
            Err(SyncError::NodeKeyMismatch)
        ));
        // And a stored chain that differs from the one being saved isn't overwritten.
        let conn =
            dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", crate::migrations())])
                .unwrap();
        save(&conn, g.nc.chain()).unwrap();
        assert!(matches!(
            save(&conn, theirs.chain()),
            Err(SyncError::ForkedChain)
        ));
    }

    #[test]
    fn entries_not_signed_by_the_node_are_refused() {
        let g = group();
        let mut chain = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        // The laptop tries to write membership itself.
        let forged = NodeChain {
            chain: chain.clone(),
            key: GroupKey::from_bytes(0, g.nc.key().bytes()),
        };
        let attacker = DeviceKeys::generate().unwrap();
        let entry = forged
            .sign(
                &g.laptop,
                Event::Add(AddBody {
                    keys: b64::encode(&attacker.public().to_bytes()),
                    name: "Not mine".into(),
                    kind: "desktop".into(),
                    approved_by: None,
                    epoch: 0,
                    key: wrap(&chain.group(), g.nc.key(), &attacker.public()).unwrap(),
                    earlier: vec![],
                }),
            )
            .unwrap();
        assert!(matches!(chain.append(entry), Err(SyncError::BadSignature)));
        // And an entry with a wrong link, even signed by the Node, is a fork.
        let mut tampered = forged
            .sign(
                &g.node,
                Event::Rename {
                    device: g.laptop.id().to_hex(),
                    name: "X".into(),
                },
            )
            .unwrap();
        let mut wire: EntryWire = serde_json::from_slice(&tampered.bytes).unwrap();
        wire.prev = b64::encode(&[0u8; 32]);
        tampered.bytes = serde_json::to_vec(&wire).unwrap();
        tampered.signature = g.node.sign(&tampered.bytes);
        assert!(matches!(
            chain.append(tampered),
            Err(SyncError::ForkedChain)
        ));
    }

    #[test]
    fn the_node_cant_be_removed_and_a_rotation_must_cover_the_members() {
        let mut g = group();
        assert!(g.nc.remove(&g.node, g.node.id(), g.laptop.id(), 0).is_err());
        // A Node that leaves someone out of a rotation writes an entry every device refuses.
        let mut copy = Chain::from_entries(g.nc.chain().entries(), &g.node.public()).unwrap();
        let partial = NodeChain {
            chain: copy.clone(),
            key: GroupKey::from_bytes(0, g.nc.key().bytes()),
        };
        let next = GroupKey::generate(1).unwrap();
        let only_laptop = vec![wrap(&copy.group(), &next, &g.laptop.public()).unwrap()];
        let entry = partial.sign(
            &g.node,
            Event::Rotate(RotateBody {
                epoch: 1,
                keys: only_laptop,
            }),
        );
        assert!(copy.append(entry.unwrap()).is_err());
    }

    #[test]
    fn the_chain_and_keys_are_kept_and_checked_again_on_load() {
        let mut g = group();
        let conn =
            dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", crate::migrations())])
                .unwrap();
        assert!(load(&conn, &g.node.public()).unwrap().is_none());
        save(&conn, g.nc.chain()).unwrap();
        g.nc.remove(&g.node, g.phone.id(), g.node.id(), 0).unwrap();
        save(&conn, g.nc.chain()).unwrap();
        let loaded = load(&conn, &g.node.public()).unwrap().unwrap();
        assert_eq!(loaded.entries(), g.nc.chain().entries());
        assert_eq!(loaded.epoch(), 1);
        // A changed stored entry fails the check on load.
        conn.execute(
            "UPDATE sync_membership SET bytes = bytes || ' ' WHERE n = 1",
            [],
        )
        .unwrap();
        assert!(load(&conn, &g.node.public()).is_err());

        let store = dn_secrets::MemoryStore::new();
        let key = loaded.key_for(&g.laptop, 1).unwrap();
        store_key(&store, &loaded.group(), &key).unwrap();
        let back = load_key(&store, &loaded.group(), 1).unwrap().unwrap();
        assert_eq!(back.bytes(), key.bytes());
        assert!(load_key(&store, &loaded.group(), 0).unwrap().is_none());
        delete_key(&store, &loaded.group(), 1).unwrap();
        assert!(load_key(&store, &loaded.group(), 1).unwrap().is_none());
    }

    #[test]
    fn a_wrapped_key_only_opens_for_its_device_epoch_and_group() {
        let g = group();
        let chain = g.nc.chain();
        let w = wrap(&chain.group(), g.nc.key(), &g.laptop.public()).unwrap();
        assert!(unwrap(&chain.group(), 0, &w, &g.laptop).is_ok());
        assert!(unwrap(&chain.group(), 1, &w, &g.laptop).is_err());
        assert!(unwrap(&GroupId([0; 16]), 0, &w, &g.laptop).is_err());
        assert!(unwrap(&chain.group(), 0, &w, &g.phone).is_err());
    }
}
