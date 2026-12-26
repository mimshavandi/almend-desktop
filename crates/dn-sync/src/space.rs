//! Shared spaces (ADR-0035): one project shared between people, end-to-end encrypted, with
//! a full copy on every member's device.
//!
//! This part is the space's membership:
//! - [`chain`]: the **space chain**, a hash-chained list of entries signed by one member
//!   device, the **steward** (§3), and the steward's side that writes it. It is its own
//!   chain, separate from the device group's ([`crate::membership`]): its entries, roles and
//!   checkpoints are new, and only the patterns (hash links, `term`, `Handover`) carry over.
//! - **Space identities** (§4.1): each member device makes a fresh Ed25519 and X25519 key
//!   pair for each space it joins ([`identity`]). It signs the device's space changes and
//!   requests, and is never used anywhere else, so the Relay can't link one device across
//!   spaces by key. A space device's id is the id of its space identity.
//! - **The space key** (§4.1): 32 random bytes per epoch, kept in the secret store
//!   ([`store_key`]), wrapped to each device with HPKE in the chain.
//!
//! - [`change`]: space changes, which name the chain head they were made under (§5.1).
//! - [`verdict`]: how every member device judges every change against the chain (§7, §8).
//! - [`request`]: requests to the steward, its checks, answers and refusals (§3).
//! - [`removal`]: removing a member or device, and leaving (§6).
//! - [`marks`]: urgent removal, before the steward confirms (Amendment A2).
//! - [`standby`]: the backup owner's takeover claim (Amendment A1.2).
//! - [`takeover`]: following a takeover, and races with the old steward (A1.2–A1.4).

pub mod chain;
pub mod change;
pub mod marks;
pub mod removal;
pub mod request;
pub mod standby;
pub mod takeover;
pub mod verdict;

pub use chain::{Chain, CutoffAt, Device, Entry, Event, Member, StewardChain};

use crate::b64;
use crate::change::GroupId;
use crate::envelope::GroupKey;
use crate::identity::{DeviceKeys, PublicIdentity};
use crate::pairing::{MailboxId, valid_relay_url};
use crate::{Result, SyncError};
use dn_secrets::{Secret, SecretId, SecretStore};
use serde::{Deserialize, Serialize};
use std::fmt;
use zeroize::Zeroizing;

/// A space's id: 16 random bytes, a dn-sync group id (§1).
pub type SpaceId = GroupId;

/// A member (a person in the space): 16 random bytes, made by the steward.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MemberId(pub [u8; 16]);

impl MemberId {
    pub fn random() -> Result<Self> {
        let mut b = [0u8; 16];
        aws_lc_rs::rand::fill(&mut b).map_err(|_| SyncError::Crypto("random"))?;
        Ok(Self(b))
    }

    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Lowercase hex only, so one member has one spelling.
    pub fn from_hex(text: &str) -> Option<Self> {
        if text.len() != 32 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return None;
        }
        let mut out = [0u8; 16];
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(Self(out))
    }
}

impl fmt::Debug for MemberId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MemberId({})", self.to_hex())
    }
}

/// A member's role (§7), lowest first, so `<` means "less allowed".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Viewer,
    Commenter,
    Editor,
    Owner,
}

/// A device's Relay mailbox as the chain names it: the Relay's URL and the mailbox owner's
/// two public keys, which give its id ([`MailboxId::of`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mailbox {
    pub relay: String,
    pub keys: String,
}

impl Mailbox {
    pub fn new(relay: &str, owner: &PublicIdentity) -> Result<Self> {
        let mailbox = Self {
            relay: relay.to_owned(),
            keys: b64::encode(&owner.to_bytes()),
        };
        mailbox.owner()?;
        Ok(mailbox)
    }

    /// The mailbox owner's keys, after checking the URL.
    pub fn owner(&self) -> Result<PublicIdentity> {
        if !valid_relay_url(&self.relay) {
            return Err(SyncError::Protocol("bad Relay address in a mailbox"));
        }
        let keys =
            b64::decode_array::<64>(&self.keys).ok_or(SyncError::Protocol("bad mailbox keys"))?;
        Ok(PublicIdentity::from_bytes(&keys))
    }

    pub fn id(&self) -> Result<MailboxId> {
        Ok(MailboxId::of(&self.owner()?))
    }
}

fn space_text(space: &SpaceId) -> String {
    b64::encode(&space.0)
}

/// This device's identity for `space`, made on first use and kept in the secret store under
/// `device/space.<space>.identity`. A store that fails is an error, never a reason to make
/// new keys; stored keys that can't be read are reported as damaged and left in place.
pub fn identity(store: &dyn SecretStore, space: &SpaceId) -> Result<DeviceKeys> {
    let id = SecretId::device(format!("space.{}.identity", space_text(space)));
    DeviceKeys::load_or_create_at(store, &id)
}

fn key_id(space: &SpaceId, epoch: u32) -> SecretId {
    SecretId::device(format!("space.{}.key.{epoch}", space_text(space)))
}

/// Keeps a space key in the secret store, never in SQLite or logs.
pub fn store_key(store: &dyn SecretStore, space: &SpaceId, key: &GroupKey) -> Result<()> {
    let text = Zeroizing::new(b64::encode(key.bytes()));
    store.set(&key_id(space, key.epoch), &Secret::new(text.as_str()))?;
    Ok(())
}

/// A space key from the secret store; `None` when it isn't there (the device unwraps it from
/// the chain again).
pub fn load_key(store: &dyn SecretStore, space: &SpaceId, epoch: u32) -> Result<Option<GroupKey>> {
    let Some(secret) = store.get(&key_id(space, epoch))? else {
        return Ok(None);
    };
    let bytes = Zeroizing::new(
        b64::decode_array::<32>(secret.expose()).ok_or(SyncError::DamagedKeys("space key"))?,
    );
    Ok(Some(GroupKey::from_bytes(epoch, &bytes)))
}

pub(crate) const MIGRATION: &str = "
-- Each shared space's chain as its stewards signed it, in order (ADR-0035 §3).
CREATE TABLE sync_space_chain (
    space     BLOB    NOT NULL CHECK (length(space) = 16),
    n         INTEGER NOT NULL,
    bytes     BLOB    NOT NULL,
    signature BLOB    NOT NULL CHECK (length(signature) = 64),
    PRIMARY KEY (space, n)
) WITHOUT ROWID;
";

/// Stores the entries of `chain` not stored yet. What is stored must be the start of this
/// chain; anything else is refused, never overwritten. Runs in a savepoint, so it joins the
/// caller's transaction when there is one.
pub fn save(conn: &rusqlite::Connection, chain: &Chain) -> Result<()> {
    let sp = dn_store::savepoint(conn, "sync_space_chain_save")?;
    match save_entries(conn, chain) {
        Ok(()) => {
            sp.release()?;
            Ok(())
        }
        Err(e) => {
            if let Err(re) = sp.rollback() {
                eprintln!("space chain save: rolling back failed: {re}");
            }
            Err(e)
        }
    }
}

/// After a race this device's chain lost (A1.4): replaces the stored entries after `base`,
/// the last entry the branches share, with `chain`'s. Joins the caller's transaction, in
/// which the voided branch is kept ([`takeover::keep_voided`]), so both are stored or
/// neither.
pub(crate) fn replace_after(conn: &rusqlite::Connection, chain: &Chain, base: u64) -> Result<()> {
    let sp = dn_store::savepoint(conn, "sync_space_chain_replace")?;
    let out = (|| {
        conn.execute(
            "DELETE FROM sync_space_chain WHERE space = ?1 AND n > ?2",
            rusqlite::params![
                chain.space().0.as_slice(),
                i64::try_from(base).map_err(|_| SyncError::Protocol("bad position"))?
            ],
        )?;
        save_entries(conn, chain)
    })();
    match out {
        Ok(()) => {
            sp.release()?;
            Ok(())
        }
        Err(e) => {
            if let Err(re) = sp.rollback() {
                eprintln!("space chain replace: rolling back failed: {re}");
            }
            Err(e)
        }
    }
}

fn save_entries(conn: &rusqlite::Connection, chain: &Chain) -> Result<()> {
    let space = chain.space().0;
    let stored = read_rows(conn, &space)?;
    if stored.len() > chain.entries().len() {
        return Err(SyncError::Protocol(
            "the stored space chain is ahead of this copy; load it again",
        ));
    }
    for (i, row) in stored.iter().enumerate() {
        let same = chain.entries().get(i).is_some_and(|e| {
            row.0 == i as i64
                && row.1.as_deref() == Some(e.bytes.as_slice())
                && row.2.as_deref() == Some(e.signature.as_slice())
        });
        if !same {
            return Err(SyncError::ForkedChain);
        }
    }
    for (n, e) in chain.entries().iter().enumerate().skip(stored.len()) {
        conn.execute(
            "INSERT INTO sync_space_chain (space, n, bytes, signature) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![space.as_slice(), n as i64, e.bytes, e.signature.as_slice()],
        )?;
    }
    Ok(())
}

type Row = (i64, Option<Vec<u8>>, Option<Vec<u8>>);

fn read_rows(conn: &rusqlite::Connection, space: &[u8; 16]) -> Result<Vec<Row>> {
    let mut stmt = conn
        .prepare("SELECT n, bytes, signature FROM sync_space_chain WHERE space = ?1 ORDER BY n")?;
    // A value of the wrong type (a damaged database) reads as `None`: an unreadable entry.
    let blob = |r: &rusqlite::Row<'_>, i: usize| -> rusqlite::Result<Option<Vec<u8>>> {
        Ok(r.get_ref(i)?.as_blob().ok().map(<[u8]>::to_vec))
    };
    let rows = stmt
        .query_map([space.as_slice()], |r| {
            Ok((r.get::<_, i64>(0)?, blob(r, 1)?, blob(r, 2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// Loads and checks the stored chain of `space`, if any, against the steward this device
/// pinned when it joined (the one in the invitation, or its own key for the space's
/// creator). The caller keeps that pin apart from the chain: a pin read back from the
/// stored chain itself would check nothing. The branches this device voided come back with
/// it ([`takeover::load`]).
pub fn load(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    steward: &PublicIdentity,
) -> Result<Option<Chain>> {
    let mut entries = Vec::new();
    for (i, (n, bytes, sig)) in read_rows(conn, &space.0)?.into_iter().enumerate() {
        let damaged = || SyncError::Protocol("damaged space chain entry");
        let (Some(bytes), Some(sig)) = (bytes, sig) else {
            return Err(damaged());
        };
        if n != i as i64 {
            return Err(damaged());
        }
        let signature: [u8; 64] = sig.try_into().map_err(|_| damaged())?;
        entries.push(Entry { bytes, signature });
    }
    if entries.is_empty() {
        return Ok(None);
    }
    let mut chain = Chain::from_stored(&entries, steward)?;
    if chain.space() != *space {
        return Err(SyncError::Protocol("a stored chain of another space"));
    }
    takeover::load(conn, &mut chain)?;
    Ok(Some(chain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_secrets::MemoryStore;

    #[test]
    fn each_space_gets_its_own_identity_and_keeps_it() {
        let store = MemoryStore::new();
        let a = GroupId::random().unwrap();
        let b = GroupId::random().unwrap();
        let in_a = identity(&store, &a).unwrap();
        assert_eq!(identity(&store, &a).unwrap().public(), in_a.public());
        let in_b = identity(&store, &b).unwrap();
        assert_ne!(in_a.public().ed25519, in_b.public().ed25519);
        assert_ne!(in_a.public().x25519, in_b.public().x25519);
        // Neither is the device's own identity.
        let own = DeviceKeys::load_or_create(&store).unwrap();
        assert_ne!(own.public(), in_a.public());
    }

    #[test]
    fn two_first_calls_at_once_make_one_identity() {
        let store = std::sync::Arc::new(MemoryStore::new());
        let space = GroupId::random().unwrap();
        let ids: Vec<_> = (0..8)
            .map(|_| {
                let store = store.clone();
                std::thread::spawn(move || identity(store.as_ref(), &space).unwrap().id())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect();
        assert!(ids.iter().all(|id| *id == ids[0]));
    }

    #[test]
    fn space_keys_are_kept_per_space_and_epoch() {
        let store = MemoryStore::new();
        let a = GroupId::random().unwrap();
        let b = GroupId::random().unwrap();
        let key = GroupKey::generate(3).unwrap();
        store_key(&store, &a, &key).unwrap();
        assert_eq!(
            load_key(&store, &a, 3).unwrap().unwrap().bytes(),
            key.bytes()
        );
        assert!(load_key(&store, &a, 2).unwrap().is_none());
        assert!(load_key(&store, &b, 3).unwrap().is_none());
    }

    #[test]
    fn member_ids_have_one_spelling() {
        let id = MemberId::random().unwrap();
        assert_eq!(MemberId::from_hex(&id.to_hex()), Some(id));
        assert_eq!(MemberId::from_hex(&id.to_hex().to_uppercase()), None);
        assert_eq!(MemberId::from_hex("00"), None);
    }

    #[test]
    fn a_mailbox_needs_an_https_relay_and_two_keys() {
        let owner = DeviceKeys::generate().unwrap().public();
        let m = Mailbox::new("https://relay.example", &owner).unwrap();
        assert_eq!(m.id().unwrap(), MailboxId::of(&owner));
        assert!(Mailbox::new("http://relay.example", &owner).is_err());
        let short = Mailbox {
            relay: "https://relay.example".into(),
            keys: b64::encode(&[1u8; 32]),
        };
        assert!(short.owner().is_err());
    }
}
