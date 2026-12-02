//! Signed requests and delivery grants (ADR-0016 §1, §2). No accounts, passwords or bearer
//! tokens: an owner's request is an Ed25519 signature over the operation, the mailbox, a
//! time, a random nonce and the hash of the body, so it can't be replayed on another
//! mailbox or operation, or after a short window.

use crate::limits::Limits;
use crate::rate::Hashed;
use crate::{RelayError, Result};
use aws_lc_rs::digest::{SHA256, digest};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use dn_sync::pairing::MailboxId;
use dn_sync::{DeviceKeys, b64};
use std::collections::{HashMap, HashSet, VecDeque};

/// How far a request's time may differ from the Relay's clock.
pub const SKEW_SECS: u64 = 120;
/// Requests one key can have in flight inside the replay window (240 s): about 2 a second,
/// enough for a device sending a chunked sync (ADR-0016 §4.3) and fetching meanwhile.
/// Requests that can't work are refused before they take a slot.
const MAX_NONCES_PER_SIGNER: u32 = 512;
const REQUEST_LABEL: &[u8] = b"almend-relay-request-v1";
const GRANT_LABEL: &[u8] = b"almend-relay-grant-v1";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Create = 1,
    Fetch = 2,
    Ack = 3,
    Close = 4,
    Deliver = 5,
    Stats = 6,
}

fn bad_header() -> RelayError {
    RelayError::Invalid("the signature header is malformed")
}

fn hash(bytes: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    out.copy_from_slice(digest(&SHA256, bytes).as_ref());
    out
}

fn verify(ed25519: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
    UnparsedPublicKey::new(&ED25519, ed25519)
        .verify(message, signature)
        .map_err(|_| RelayError::BadSignature)
}

#[derive(Clone, Debug)]
pub struct SignedRequest {
    pub op: Op,
    pub mailbox: MailboxId,
    /// Unix seconds, from the signer's clock.
    pub time: u64,
    pub nonce: [u8; 16],
    pub body_hash: [u8; 32],
    pub signature: [u8; 64],
}

fn signing_bytes(
    op: Op,
    mailbox: &MailboxId,
    time: u64,
    nonce: &[u8; 16],
    body_hash: &[u8; 32],
) -> Vec<u8> {
    let mut v = Vec::with_capacity(REQUEST_LABEL.len() + 1 + 32 + 8 + 16 + 32);
    v.extend_from_slice(REQUEST_LABEL);
    v.push(op as u8);
    v.extend_from_slice(&mailbox.0);
    v.extend_from_slice(&time.to_be_bytes());
    v.extend_from_slice(nonce);
    v.extend_from_slice(body_hash);
    v
}

impl SignedRequest {
    /// Signs a request for `mailbox` with `keys`, over `body` (empty when there is none).
    pub fn sign(
        keys: &DeviceKeys,
        op: Op,
        mailbox: MailboxId,
        body: &[u8],
        now: u64,
    ) -> Result<Self> {
        let mut nonce = [0u8; 16];
        SystemRandom::new()
            .fill(&mut nonce)
            .map_err(|_| RelayError::Invalid("no random numbers"))?;
        let body_hash = hash(body);
        let signature = keys.sign(&signing_bytes(op, &mailbox, now, &nonce, &body_hash));
        Ok(Self {
            op,
            mailbox,
            time: now,
            nonce,
            body_hash,
            signature,
        })
    }

    /// The `X-Relay-Sig` header value: `time.nonce.signature`, the last two in base64url.
    pub fn to_header(&self) -> String {
        format!(
            "{}.{}.{}",
            self.time,
            b64::encode(&self.nonce),
            b64::encode(&self.signature)
        )
    }

    /// Reads the header for a request of kind `op` on `mailbox` whose signed body is `body`.
    /// Nothing is checked yet: call [`SignedRequest::check`].
    pub fn from_header(op: Op, mailbox: MailboxId, header: &str, body: &[u8]) -> Result<Self> {
        let bad = RelayError::Invalid("the signature header is malformed");
        let mut parts = header.split('.');
        let (Some(t), Some(n), Some(sg), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad);
        };
        Ok(Self {
            op,
            mailbox,
            time: t.parse().map_err(|_| bad_header())?,
            nonce: b64::decode_array::<16>(n).ok_or_else(bad_header)?,
            body_hash: hash(body),
            signature: b64::decode_array::<64>(sg).ok_or(bad)?,
        })
    }

    /// Checks the time, the body and the signature by `signer` (an Ed25519 key), then
    /// records the nonce. The nonce is recorded only for a request that checks, so
    /// garbage can't fill the cache.
    pub fn check(
        &self,
        signer: &[u8; 32],
        body: &[u8],
        now: u64,
        nonces: &mut NonceCache,
        slot: Slot,
    ) -> Result<()> {
        if self.time.abs_diff(now) > SKEW_SECS {
            return Err(RelayError::BadTime);
        }
        if hash(body) != self.body_hash {
            return Err(RelayError::BadSignature);
        }
        verify(
            signer,
            &signing_bytes(
                self.op,
                &self.mailbox,
                self.time,
                &self.nonce,
                &self.body_hash,
            ),
            &self.signature,
        )?;
        nonces.insert(*signer, self.nonce, slot, now)
    }
}

/// Nonces seen in the last two skew windows, in memory only. A request's nonce is kept
/// per signer, and one signer can hold only a few at once, so someone making keys of their
/// own can't fill the cache for everyone else's requests.
#[derive(Default, Debug)]
pub struct NonceCache {
    seen: HashSet<([u8; 32], [u8; 16])>,
    /// In the order they were recorded, so old ones leave from the front.
    order: VecDeque<(u64, [u8; 32], [u8; 16], Slot)>,
    per_signer: HashMap<[u8; 32], u32>,
    /// Slots held per sender address, and per network block (an IPv6 /48, an IPv4 /24), so
    /// no one address or block can use up everyone's share.
    per_address: HashMap<Hashed, u32>,
    per_group: HashMap<Hashed, u32>,
    /// Slots held for established mailboxes, per network block.
    established_per_group: HashMap<Hashed, u32>,
    caps: Caps,
}

#[derive(Clone, Copy, Debug)]
struct Caps {
    total: usize,
    reserve: usize,
    reserve_group: Option<u32>,
    address: Option<u32>,
    group: Option<u32>,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            total: 200_000,
            reserve: 0,
            reserve_group: None,
            address: None,
            group: None,
        }
    }
}

/// Where a request's replay-cache slot is charged: its sender address and network block,
/// and whether it is for a mailbox that has existed a while (the part of the cache kept
/// back for those).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub address: Hashed,
    pub group: Hashed,
    pub established: bool,
}

impl NonceCache {
    /// How many nonces are remembered.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// A cache sized and shared as `limits` say.
    pub fn with_caps(limits: &Limits) -> Self {
        Self::with(Caps {
            total: limits.nonce_cap,
            reserve: limits.nonce_reserve,
            reserve_group: Some(limits.nonce_reserve_per_group),
            address: Some(limits.nonces_per_address),
            group: Some(limits.nonces_per_group),
        })
    }

    fn with(caps: Caps) -> Self {
        Self {
            caps,
            ..Self::default()
        }
    }

    fn insert(&mut self, signer: [u8; 32], nonce: [u8; 16], slot: Slot, now: u64) -> Result<()> {
        while let Some(&(at, who, n, old)) = self.order.front() {
            if at.saturating_add(2 * SKEW_SECS) >= now {
                break;
            }
            self.order.pop_front();
            self.seen.remove(&(who, n));
            if let Some(c) = self.per_signer.get_mut(&who) {
                *c -= 1;
                if *c == 0 {
                    self.per_signer.remove(&who);
                }
            }
            if let Some(c) = self.per_address.get_mut(&old.address) {
                *c -= 1;
                if *c == 0 {
                    self.per_address.remove(&old.address);
                }
            }
            if let Some(c) = self.per_group.get_mut(&old.group) {
                *c -= 1;
                if *c == 0 {
                    self.per_group.remove(&old.group);
                }
            }
            if old.established
                && let Some(c) = self.established_per_group.get_mut(&old.group)
            {
                *c -= 1;
                if *c == 0 {
                    self.established_per_group.remove(&old.group);
                }
            }
        }
        if self.seen.contains(&(signer, nonce)) {
            return Err(RelayError::Replay);
        }
        let held = self.per_signer.get(&signer).copied().unwrap_or(0);
        let from_here = self.per_address.get(&slot.address).copied().unwrap_or(0);
        let from_block = self.per_group.get(&slot.group).copied().unwrap_or(0);
        // Requests for new mailboxes can't use the part of the cache kept for old ones,
        // and one network block can hold only a small part of that reserve: a mailbox is
        // established by waiting an hour, which a patient attacker can do in bulk.
        let open_room = self.caps.total.saturating_sub(self.caps.reserve);
        let room = if slot.established {
            self.caps.total
        } else {
            open_room
        };
        let reserve_held = self
            .established_per_group
            .get(&slot.group)
            .copied()
            .unwrap_or(0);
        let past_reserve_share = slot.established
            && self.seen.len() >= open_room
            && self
                .caps
                .reserve_group
                .is_some_and(|cap| reserve_held >= cap);
        if past_reserve_share
            || held >= MAX_NONCES_PER_SIGNER
            || self.caps.address.is_some_and(|cap| from_here >= cap)
            || self.caps.group.is_some_and(|cap| from_block >= cap)
            || self.seen.len() >= room
        {
            return Err(RelayError::RateLimited);
        }
        self.seen.insert((signer, nonce));
        self.order.push_back((now, signer, nonce, slot));
        *self.per_signer.entry(signer).or_insert(0) += 1;
        *self.per_address.entry(slot.address).or_insert(0) += 1;
        *self.per_group.entry(slot.group).or_insert(0) += 1;
        if slot.established {
            *self.established_per_group.entry(slot.group).or_insert(0) += 1;
        }
        Ok(())
    }
}

/// The owner's statement that `sender` may deliver to a restricted mailbox until
/// `expires_at` (ADR-0016 §1). Paired devices get one when they pair.
#[derive(Clone, Debug)]
pub struct DeliveryGrant {
    pub mailbox: MailboxId,
    pub sender: [u8; 32],
    pub expires_at: u64,
    pub signature: [u8; 64],
}

fn grant_bytes(mailbox: &MailboxId, sender: &[u8; 32], expires_at: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(GRANT_LABEL.len() + 72);
    v.extend_from_slice(GRANT_LABEL);
    v.extend_from_slice(&mailbox.0);
    v.extend_from_slice(sender);
    v.extend_from_slice(&expires_at.to_be_bytes());
    v
}

impl DeliveryGrant {
    /// Mailbox, sender, expiry (big-endian) and signature: 136 bytes, base64url.
    pub fn to_text(&self) -> String {
        let mut v = Vec::with_capacity(136);
        v.extend_from_slice(&self.mailbox.0);
        v.extend_from_slice(&self.sender);
        v.extend_from_slice(&self.expires_at.to_be_bytes());
        v.extend_from_slice(&self.signature);
        b64::encode(&v)
    }

    pub fn from_text(text: &str) -> Result<Self> {
        let raw = b64::decode(text)
            .filter(|v| v.len() == 136)
            .ok_or(RelayError::BadGrant)?;
        let arr = |r: std::ops::Range<usize>| &raw[r];
        Ok(Self {
            mailbox: MailboxId(arr(0..32).try_into().map_err(|_| RelayError::BadGrant)?),
            sender: arr(32..64).try_into().map_err(|_| RelayError::BadGrant)?,
            expires_at: u64::from_be_bytes(
                arr(64..72).try_into().map_err(|_| RelayError::BadGrant)?,
            ),
            signature: arr(72..136).try_into().map_err(|_| RelayError::BadGrant)?,
        })
    }

    pub fn issue(owner: &DeviceKeys, sender_ed25519: [u8; 32], expires_at: u64) -> Self {
        let mailbox = MailboxId::of(&owner.public().x25519);
        let signature = owner.sign(&grant_bytes(&mailbox, &sender_ed25519, expires_at));
        Self {
            mailbox,
            sender: sender_ed25519,
            expires_at,
            signature,
        }
    }

    /// Valid for `mailbox`, signed by its owner and not expired.
    pub fn check(&self, owner: &[u8; 32], mailbox: &MailboxId, now: u64) -> Result<()> {
        if self.mailbox != *mailbox || self.expires_at <= now {
            return Err(RelayError::BadGrant);
        }
        verify(
            owner,
            &grant_bytes(&self.mailbox, &self.sender, self.expires_at),
            &self.signature,
        )
        .map_err(|_| RelayError::BadGrant)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sender address, as the limiter hashes it.
    const A: Slot = Slot {
        address: [7; 16],
        group: [9; 16],
        established: false,
    };

    fn keys() -> DeviceKeys {
        DeviceKeys::generate().unwrap()
    }

    #[test]
    fn a_signed_request_checks_once() {
        let k = keys();
        let id = MailboxId::of(&k.public().x25519);
        let mut n = NonceCache::default();
        let r = SignedRequest::sign(&k, Op::Fetch, id, b"", 1000).unwrap();
        r.check(&k.public().ed25519, b"", 1010, &mut n, A).unwrap();
        assert!(matches!(
            r.check(&k.public().ed25519, b"", 1011, &mut n, A),
            Err(RelayError::Replay)
        ));
    }

    #[test]
    fn another_key_body_or_time_fails() {
        let k = keys();
        let id = MailboxId::of(&k.public().x25519);
        let mut n = NonceCache::default();
        let r = SignedRequest::sign(&k, Op::Ack, id, b"ids", 1000).unwrap();
        assert!(matches!(
            r.check(&keys().public().ed25519, b"ids", 1000, &mut n, A),
            Err(RelayError::BadSignature)
        ));
        assert!(matches!(
            r.check(&k.public().ed25519, b"other", 1000, &mut n, A),
            Err(RelayError::BadSignature)
        ));
        assert!(matches!(
            r.check(&k.public().ed25519, b"ids", 1000 + SKEW_SECS + 1, &mut n, A),
            Err(RelayError::BadTime)
        ));
        assert!(matches!(
            r.check(&k.public().ed25519, b"ids", 1000 - SKEW_SECS - 1, &mut n, A),
            Err(RelayError::BadTime)
        ));
        // None of the failures used the nonce up.
        r.check(&k.public().ed25519, b"ids", 1000, &mut n, A)
            .unwrap();
    }

    #[test]
    fn a_request_does_not_move_to_another_operation_or_mailbox() {
        let k = keys();
        let id = MailboxId::of(&k.public().x25519);
        let mut n = NonceCache::default();
        let mut r = SignedRequest::sign(&k, Op::Fetch, id, b"", 1000).unwrap();
        r.op = Op::Close;
        assert!(r.check(&k.public().ed25519, b"", 1000, &mut n, A).is_err());
        let mut r = SignedRequest::sign(&k, Op::Fetch, id, b"", 1000).unwrap();
        r.mailbox = MailboxId([9; 32]);
        assert!(r.check(&k.public().ed25519, b"", 1000, &mut n, A).is_err());
    }

    #[test]
    fn one_key_can_not_fill_the_cache_for_everyone() {
        let mut n = NonceCache::default();
        let mine = [1u8; 32];
        for i in 0..MAX_NONCES_PER_SIGNER {
            let mut nonce = [0u8; 16];
            nonce[..4].copy_from_slice(&i.to_be_bytes());
            n.insert(mine, nonce, A, 1000).unwrap();
        }
        assert!(matches!(
            n.insert(mine, [200; 16], A, 1000),
            Err(RelayError::RateLimited)
        ));
        // Another signer is unaffected, and mine can send again once the window has passed.
        n.insert([2u8; 32], [0; 16], A, 1000).unwrap();
        n.insert(mine, [200; 16], A, 1000 + 2 * SKEW_SECS + 1)
            .unwrap();
        assert_eq!(n.per_signer.get(&mine), Some(&1));
        // The same nonce under another key is not a replay.
        n.insert([3u8; 32], [200; 16], A, 2000 + 2 * SKEW_SECS)
            .unwrap();
    }

    fn slot(address: u8, group: u8, established: bool) -> Slot {
        Slot {
            address: [address; 16],
            group: [group; 16],
            established,
        }
    }

    #[test]
    fn one_address_or_one_network_block_can_not_use_up_everyones_share() {
        let mut n = NonceCache::with(Caps {
            total: 100,
            reserve: 0,
            reserve_group: None,
            address: Some(3),
            group: Some(5),
        });
        // Many throwaway keys behind one address stop at the address's share...
        for i in 0..3u8 {
            n.insert([i; 32], [i; 16], slot(1, 1, false), 1000).unwrap();
        }
        assert!(matches!(
            n.insert([9; 32], [9; 16], slot(1, 1, false), 1000),
            Err(RelayError::RateLimited)
        ));
        // ...a block of many addresses stops at the block's share (5 in all, 3 used)...
        n.insert([10; 32], [10; 16], slot(2, 1, false), 1000)
            .unwrap();
        n.insert([11; 32], [11; 16], slot(3, 1, false), 1000)
            .unwrap();
        assert!(matches!(
            n.insert([12; 32], [12; 16], slot(4, 1, false), 1000),
            Err(RelayError::RateLimited)
        ));
        // ...and another block is untouched.
        n.insert([13; 32], [13; 16], slot(5, 2, false), 1000)
            .unwrap();
        // The share comes back after the window.
        n.insert(
            [9; 32],
            [8; 16],
            slot(1, 1, false),
            1000 + 2 * SKEW_SECS + 1,
        )
        .unwrap();
    }

    #[test]
    fn a_flood_of_new_mailboxes_leaves_room_for_old_ones() {
        let mut n = NonceCache::with(Caps {
            total: 10,
            reserve: 4,
            reserve_group: None,
            address: None,
            group: None,
        });
        // Many blocks, each within its share, fill what is open to new mailboxes...
        for i in 0..6u8 {
            n.insert([i; 32], [i; 16], slot(i, i, false), 1000).unwrap();
        }
        assert!(matches!(
            n.insert([20; 32], [20; 16], slot(20, 20, false), 1000),
            Err(RelayError::RateLimited)
        ));
        // ...and an owner of an established mailbox still gets through, up to the whole cache.
        for i in 30..34u8 {
            n.insert([i; 32], [i; 16], slot(i, i, true), 1000).unwrap();
        }
        assert!(matches!(
            n.insert([40; 32], [40; 16], slot(40, 40, true), 1000),
            Err(RelayError::RateLimited)
        ));
    }

    #[test]
    fn one_block_can_not_age_its_way_into_the_whole_reserve() {
        let mut n = NonceCache::with(Caps {
            total: 10,
            reserve: 6,
            reserve_group: Some(2),
            address: None,
            group: None,
        });
        // The part open to everyone (4 of 10) fills with new mailboxes.
        for i in 0..4u8 {
            n.insert([i; 32], [i; 16], slot(i, i, false), 1000).unwrap();
        }
        // Established mailboxes may use the reserve, but a block only 2 of its 6.
        for i in 10..12u8 {
            n.insert([i; 32], [i; 16], slot(i, 50, true), 1000).unwrap();
        }
        assert!(matches!(
            n.insert([12; 32], [12; 16], slot(12, 50, true), 1000),
            Err(RelayError::RateLimited)
        ));
        // Other blocks still have theirs, until the cache is full.
        for (i, block) in [(20u8, 51u8), (21, 51), (22, 52), (23, 52)] {
            n.insert([i; 32], [i; 16], slot(i, block, true), 1000)
                .unwrap();
        }
        assert!(matches!(
            n.insert([30; 32], [30; 16], slot(30, 53, true), 1000),
            Err(RelayError::RateLimited)
        ));
        // After the window, the block's share is free again.
        n.insert(
            [12; 32],
            [12; 16],
            slot(12, 50, true),
            1000 + 2 * SKEW_SECS + 1,
        )
        .unwrap();
    }

    #[test]
    fn old_nonces_are_forgotten_after_the_window() {
        let k = keys();
        let id = MailboxId::of(&k.public().x25519);
        let mut n = NonceCache::default();
        let r = SignedRequest::sign(&k, Op::Fetch, id, b"", 1000).unwrap();
        r.check(&k.public().ed25519, b"", 1000, &mut n, A).unwrap();
        let later = SignedRequest::sign(&k, Op::Fetch, id, b"", 2000).unwrap();
        later
            .check(&k.public().ed25519, b"", 2000, &mut n, A)
            .unwrap();
        assert_eq!(n.seen.len(), 1);
        assert_eq!(n.order.len(), 1);
    }

    #[test]
    fn a_grant_names_one_mailbox_sender_and_time() {
        let owner = keys();
        let sender = keys();
        let id = MailboxId::of(&owner.public().x25519);
        let g = DeliveryGrant::issue(&owner, sender.public().ed25519, 5000);
        g.check(&owner.public().ed25519, &id, 4999).unwrap();
        assert!(g.check(&owner.public().ed25519, &id, 5000).is_err());
        assert!(
            g.check(&owner.public().ed25519, &MailboxId([1; 32]), 100)
                .is_err()
        );
        assert!(g.check(&sender.public().ed25519, &id, 100).is_err());
        let mut forged = g.clone();
        forged.sender = keys().public().ed25519;
        assert!(forged.check(&owner.public().ed25519, &id, 100).is_err());
    }
}
