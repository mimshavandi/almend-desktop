// SPDX-License-Identifier: Elastic-2.0
//! Space changes (ADR-0035 §5.1): a dn-sync change that also names the chain head it was made
//! under, `head` and `head_pos`, signed by the author's space identity and sealed with the
//! space key.
//!
//! The envelope has dn-sync's outside (version, space id, epoch, salt), so
//! [`dn_sync::envelope::header`] reads its epoch, but its own HKDF label and associated data,
//! so a space change never opens as a device group's change or a snapshot, nor the other way
//! round. The signed bytes start with their own label too. [`open`] checks only the seal and
//! the format: **an [`Opened`] change is not authenticated** until
//! [`super::verdict::judge`] checks the author's signature with its key from the chain.

use dn_sync::b64;
use dn_sync::change::{Change, MAX_CHANGE_BYTES, Op, Vector};
use dn_sync::envelope::{GroupKey, change_hash, open_blob_unchecked, seal_blob};
use dn_sync::hlc::Hlc;
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync::{Result, SyncError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const VERSION: u32 = 1;
const LABEL: &[u8] = b"dn-space v1 change";
/// Signed change bytes start with this label, so the author's signature over a change can't
/// be taken for one over anything else its space identity signs.
const PREFIX: &[u8] = b"dn-space-change v1\n";

/// A change in a space, with the chain head its author held.
#[derive(Clone, Debug, PartialEq)]
pub struct SpaceChange {
    /// `group` is the space; `epoch` the key it is sealed with.
    pub change: Change,
    /// The hash of the chain entry at `head_pos`, as the author holds it.
    pub head: [u8; 32],
    pub head_pos: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    v: u32,
    space: String,
    epoch: u32,
    author: String,
    seq: u64,
    deps: BTreeMap<String, u64>,
    hlc: u64,
    ops: Vec<Op>,
    head: String,
    head_pos: u64,
}

fn bad(what: &'static str) -> SyncError {
    SyncError::Protocol(what)
}

/// Lowercase hex only, so one device has one spelling in signed bytes.
fn device(text: &str) -> Result<DeviceId> {
    DeviceId::from_hex(text)
        .filter(|d| d.to_hex() == text)
        .ok_or(bad("bad device id in a space change"))
}

impl SpaceChange {
    /// The bytes that are signed and sealed.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let c = &self.change;
        let wire = Wire {
            v: VERSION,
            space: b64::encode(&c.group.0),
            epoch: c.epoch,
            author: c.author.to_hex(),
            seq: c.seq,
            deps: c.deps.0.iter().map(|(d, s)| (d.to_hex(), *s)).collect(),
            hlc: c.hlc.0,
            ops: c.ops.clone(),
            head: b64::encode(&self.head),
            head_pos: self.head_pos,
        };
        let mut bytes = PREFIX.to_vec();
        serde_json::to_writer(&mut bytes, &wire).map_err(|_| bad("encode space change"))?;
        if bytes.len() > MAX_CHANGE_BYTES {
            return Err(bad("space change too large"));
        }
        Ok(bytes)
    }

    /// Reads a space change. Strict: unknown fields, another version or a malformed id is
    /// refused, and a change follows its author's previous one.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_CHANGE_BYTES {
            return Err(bad("space change too large"));
        }
        let json = bytes
            .strip_prefix(PREFIX)
            .ok_or(bad("not a space change"))?;
        let wire: Wire =
            serde_json::from_slice(json).map_err(|_| bad("unreadable space change"))?;
        if wire.v != VERSION {
            return Err(bad("unknown space change version"));
        }
        let author = device(&wire.author)?;
        if wire.seq == 0 {
            return Err(bad("change numbers start at 1"));
        }
        let mut deps = Vector::default();
        for (d, s) in wire.deps {
            deps.set(device(&d)?, s);
        }
        if deps.get(author) != wire.seq - 1 {
            return Err(bad("a change must follow its author's previous one"));
        }
        Ok(Self {
            change: Change {
                group: dn_sync::change::GroupId(
                    b64::decode_array::<16>(&wire.space).ok_or(bad("bad space id"))?,
                ),
                epoch: wire.epoch,
                author,
                seq: wire.seq,
                deps,
                hlc: Hlc(wire.hlc),
                ops: wire.ops,
            },
            head: b64::decode_array::<32>(&wire.head).ok_or(bad("bad head"))?,
            head_pos: wire.head_pos,
        })
    }
}

/// Signs a space change with the author's space identity and seals it with the key of its
/// epoch.
pub fn seal(change: &SpaceChange, author: &DeviceKeys, key: &GroupKey) -> Result<Vec<u8>> {
    let c = &change.change;
    if c.author != author.id() || c.epoch != key.epoch {
        return Err(bad(
            "a change is sealed by its author, with its epoch's key",
        ));
    }
    seal_blob(LABEL, &c.group, &change.to_bytes()?, author, key)
}

/// An opened space change whose signature is not checked yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened {
    pub change: SpaceChange,
    /// The exact signed bytes and the author's signature over them.
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
    /// SHA-256 of the signed bytes: the change's identity, whatever seal it came in.
    pub hash: [u8; 32],
}

/// Opens a space envelope with `key`: the seal, the format, and that the change names the
/// space and epoch the envelope shows.
pub fn open(envelope: &[u8], key: &GroupKey) -> Result<Opened> {
    if envelope.len() > dn_sync::envelope::MAX_ENVELOPE_BYTES {
        return Err(bad("envelope too large"));
    }
    let head = dn_sync::envelope::header(envelope)?;
    let (signature, bytes) = open_blob_unchecked(LABEL, envelope, key)?;
    let change = SpaceChange::from_bytes(&bytes)?;
    if change.change.group != head.group || change.change.epoch != head.epoch {
        return Err(bad("the change names another space or epoch"));
    }
    Ok(Opened {
        change,
        hash: change_hash(&bytes),
        bytes,
        signature,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_sync::change::GroupId;

    fn sample(author: DeviceId, seq: u64) -> SpaceChange {
        let mut deps = Vector::default();
        deps.set(author, seq - 1);
        SpaceChange {
            change: Change {
                group: GroupId([3; 16]),
                epoch: 0,
                author,
                seq,
                deps,
                hlc: Hlc::from_parts(1_000, 0),
                ops: vec![],
            },
            head: [5; 32],
            head_pos: 2,
        }
    }

    #[test]
    fn a_space_change_round_trips_and_opens_only_as_one() {
        let author = DeviceKeys::generate().unwrap();
        let key = GroupKey::generate(0).unwrap();
        let c = sample(author.id(), 1);
        assert_eq!(SpaceChange::from_bytes(&c.to_bytes().unwrap()).unwrap(), c);
        let env = seal(&c, &author, &key).unwrap();
        let opened = open(&env, &key).unwrap();
        assert_eq!(opened.change, c);
        author
            .public()
            .verify_strict(&opened.bytes, &opened.signature)
            .unwrap();
        // Not a device group envelope, and not under another key.
        assert!(dn_sync::envelope::open(&env, &key, |_, _| Ok(author.public())).is_err());
        assert!(open(&env, &GroupKey::generate(0).unwrap()).is_err());
        // A device group envelope doesn't open as a space change.
        let group_env = dn_sync::envelope::seal(&c.change, &author, &key).unwrap();
        assert!(open(&group_env, &key).is_err());
    }

    #[test]
    fn malformed_space_changes_are_refused() {
        let author = DeviceKeys::generate().unwrap();
        let good = String::from_utf8(sample(author.id(), 3).to_bytes().unwrap()).unwrap();
        let upper = author.id().to_hex().to_uppercase();
        for bad in [
            good.replace("\"v\":1", "\"v\":2"),
            good.replace("dn-space-change v1\n", ""),
            good.replace("\"seq\":3", "\"seq\":0"),
            good.replace("\"seq\":3", "\"seq\":5"),
            good.replace(&author.id().to_hex(), &upper),
            good.replacen('{', "{\"extra\":1,", 1),
            good.replace(",\"head_pos\":2", ""),
        ] {
            assert!(SpaceChange::from_bytes(bad.as_bytes()).is_err(), "{bad}");
        }
    }
}
