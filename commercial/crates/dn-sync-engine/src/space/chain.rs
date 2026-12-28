// SPDX-License-Identifier: Elastic-2.0
//! The space chain (ADR-0035 §3) and the steward's side that writes it.
//!
//! **The chain:**
//! - A list of entries the steward signs and chains by hash: each entry names the space,
//!   its position (`n`, 0 for `Create`), the hash of the entry before it and the steward's
//!   `term`. Every member device keeps the whole chain and checks every entry.
//! - The first entry, `Create`, names the steward. A joining device checks it against the
//!   steward the invitation named ([`Chain::from_entries`]), so a chain made up elsewhere is
//!   refused.
//! - **A fork** is two entries at one position that the same steward signed. It can only come
//!   from a misused key; the device stops ([`SyncError::ForkedChain`]). A different entry
//!   that the steward didn't sign, or that would have been refused at that position, is
//!   refused as junk, so nobody without the key can make a device stop.
//! - `Handover` moves the steward role to another owner's desktop or Node that agreed, and
//!   raises the term by one. Every other entry keeps the term.
//! - Every entry carries `signed_at`, the signer's clock in milliseconds, which the backup
//!   owner's rules (Amendment A1) compare. Nothing in this chain trusts it otherwise.
//!
//! **The format is complete from version 1** (Amendment A): `SetStandby`, `StandbyStop`,
//! `Takeover` and `DismissRemoval` are defined, read and written, so old readers needn't be
//! upgraded when they come into use.
//!
//! **A `Takeover`** (Amendment A1.3) is the one entry not signed by the current steward: the
//! standby that stands signs it, at the claim's `based_on` + 1, at least 24 hours after the
//! claim's `signed_at`, with a new request mailbox; it raises the term by one. With reason
//! `lost`, the next entry removes the old steward device (then `Rotate`, as for any
//! removal). [`Chain::append`] refuses a `Takeover`: a device follows one only through
//! [`super::takeover::follow`], which waits 24 hours on the device's own clock first.
//!
//! **Forks and races** (A1.4, A4): a fork is two entries at one position signed by the same
//! key, and the device stops ([`SyncError::ForkedChain`]). An old-steward entry and a
//! `Takeover` at one position are a race ([`SyncError::StewardRace`]), settled from signed
//! data only ([`super::takeover::settle_race`]): the losing branch is void, and [`Chain::voided_base`]
//! tells where a change made on it is judged.
//!
//! **The backup owner** (Amendment A1.1): `SetStandby` names a desktop or Node of another
//! owner that agreed in a signed standby statement ([`standby_statement`]), or clears the
//! designation. [`Chain::standby`] gives the designation that stands at the head: it is
//! void once its device or member is removed, its member is no longer an owner, or the
//! steward changes. `StandbyStop` is the entry a returning steward writes to stop a claim
//! when it has nothing else to write (A1.2).
//!
//! **What the chain checks by itself:** signatures, links, positions and terms; that member
//! and device ids are new; that roles and cutoffs name current members and cover exactly
//! their current devices; that each key wrap names the device it is for and the current
//! epoch; that a `Rotate` covers exactly the current devices; that a removal is followed by a
//! `Rotate`; and that **the steward's own member is never removed or demoted, nor its device
//! removed**: the steward hands over first. Who may ask for what is the steward's check on
//! requests, not the chain's.
//!
//! **Keys.** `Create`, `AddDevice` and `Rotate` carry the space key of their epoch wrapped
//! with HPKE base mode to one device, with the space and the epoch in `info` and the device
//! id as associated data. A device added later gets only the current epoch's key (§4.1).
//! Entries travel sealed to each device's space identity ([`seal_entry`]), not with the
//! space key, so a device that lacks the newest epoch can still read them.

use super::{Mailbox, MemberId, Role, SpaceId};
use aws_lc_rs::digest::{SHA256, digest};
use dn_plugin_api::canonical_json;
use dn_sync::b64;
use dn_sync::change::Vector;
use dn_sync::devices::{DeviceKind, clean_name};
use dn_sync::envelope::GroupKey;
use dn_sync::identity::{DeviceId, DeviceKeys, PublicIdentity};
use dn_sync::membership::Wrapped;
use dn_sync::seal::{Sealed, open_from, seal_to_device};
use dn_sync::{Result, SyncError};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

const CHAIN_VERSION: u32 = 1;
/// Most entries a chain may hold, to bound what a device keeps and checks.
const MAX_ENTRIES: usize = 100_000;
const WRAP_INFO: &[u8] = b"dn-space v1 space key";
const ENTRY_INFO: &[u8] = b"dn-space v1 chain entry";
const HANDOVER_LABEL: &[u8] = b"dn-space-handover-accept v1\n";
/// A standby statement's signed bytes start with this label (Amendment A1.1).
const STANDBY_LABEL: &[u8] = b"dn-space-standby v1\n";
/// The longest a standby statement lives, as for requests (§3).
const MAX_STATEMENT_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// Signed entry bytes start with this label, so a space identity's signature over an entry
/// can't be taken for one over anything else it signs (changes, requests, consents).
const ENTRY_PREFIX: &[u8] = b"dn-space-entry v1\n";

/// The steward's clock, in milliseconds since the Unix epoch, for each entry's `signed_at`.
pub type Clock = fn() -> i64;

/// The request an entry answers: the request's hash and the nonce it applied (§3). Both in
/// base64url.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub request: String,
    pub nonce: String,
}

/// The last change accepted from a device under what it had before (its role, or its
/// membership).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cutoff {
    pub device: String,
    pub last_seq: u64,
}

/// The space starts: its steward, the steward's member (an owner) and epoch 0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// The steward's space identity, Ed25519 then X25519.
    pub steward: String,
    /// `desktop` or `node`.
    pub kind: String,
    pub mailbox: Mailbox,
    pub owner: String,
    pub owner_name: String,
    /// Epoch 0's key, wrapped to the steward.
    pub key: Wrapped,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddMember {
    pub member: String,
    pub name: String,
    pub role: Role,
    pub answers: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddDevice {
    /// The device's space identity.
    pub keys: String,
    pub kind: String,
    pub member: String,
    /// Its sync mailbox.
    pub mailbox: Mailbox,
    /// The current epoch and its key, wrapped to the device. Only that one (§4.1).
    pub epoch: u32,
    pub key: Wrapped,
    pub answers: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRole {
    pub member: String,
    pub role: Role,
    /// For each of the member's devices, the last change judged under the old role.
    pub cutoffs: Vec<Cutoff>,
    pub answers: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveDevice {
    pub device: String,
    /// The device that asked.
    pub requested_by: String,
    /// The last change accepted from the removed device.
    pub last_seq: u64,
    pub answers: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveMember {
    pub member: String,
    pub requested_by: String,
    /// For each of the member's devices, the last change accepted from it.
    pub cutoffs: Vec<Cutoff>,
    pub answers: Option<Answer>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rotate {
    pub epoch: u32,
    /// The new key, wrapped to exactly the current devices.
    pub keys: Vec<Wrapped>,
    pub answers: Option<Answer>,
}

/// A device's place in a checkpoint's vector.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VectorEntry {
    pub device: String,
    pub seq: u64,
}

/// A state digest at a vector (§4.3). The digest's form comes with checkpoints; the chain
/// only checks the shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    /// Ordered by device id, each device at most once.
    pub vector: Vec<VectorEntry>,
    pub digest: String,
}

/// The steward role moves to another owner's desktop or Node (§3), signed by the old
/// steward. The target agreed: `accepted` is its space identity's signature over
/// [`Chain::handover_accept_bytes`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handover {
    pub to: String,
    /// The hash of the entry before this one.
    pub based_on: String,
    pub accepted: String,
}

/// A signed message carried inside an entry (a standby statement, a takeover claim):
/// its exact bytes and its signature, in base64url.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMessage {
    pub bytes: String,
    pub signature: String,
}

/// The steward names a backup owner, or clears it (Amendment A1.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetStandby {
    /// The standby device's id, or `None` to clear it.
    pub standby: Option<String>,
    /// The standby's signed agreement, when one is named.
    pub statement: Option<SignedMessage>,
    pub answers: Option<Answer>,
}

/// The steward, back, stops a pending takeover claim (Amendment A1.2). Any steward entry at
/// the claim's `based_on` + 1 stops it; this one is for a steward with nothing else to write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StandbyStop {
    /// The claim's hash.
    pub claim: String,
}

/// The backup owner takes over as steward (Amendment A1.3), signed by the standby, not the
/// old steward. Raises the term by one. Not supported yet.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Takeover {
    /// The standby's device id.
    pub new_steward: String,
    pub old_steward: String,
    /// The hash of the entry before this one.
    pub based_on: String,
    /// The hash of the `SetStandby` that names the standby.
    pub standby_entry: String,
    pub claim: SignedMessage,
    /// The claim's co-signature by a third owner's device, where the chain at `based_on`
    /// needs one (A1.2 step 3).
    pub cosign: Option<SignedMessage>,
    pub request_mailbox: Mailbox,
}

/// The steward dismisses urgent removal marks, by their requests' hashes (Amendment A2.3).
/// Cutoffs from a voided branch (A1.4) come with the backup owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DismissRemoval {
    /// Hashes of the marks or voided entries dismissed.
    pub targets: Vec<String>,
    pub reason: String,
}

/// One space chain entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "entry", rename_all = "snake_case", deny_unknown_fields)]
pub enum Event {
    Create(Create),
    AddMember(AddMember),
    AddDevice(AddDevice),
    SetRole(SetRole),
    RemoveDevice(RemoveDevice),
    RemoveMember(RemoveMember),
    Rotate(Rotate),
    Checkpoint(Checkpoint),
    Handover(Handover),
    SetStandby(SetStandby),
    StandbyStop(StandbyStop),
    Takeover(Takeover),
    DismissRemoval(DismissRemoval),
    /// The steward's request mailbox, from now on (§3). The steward names a new one after
    /// every removal, so removed devices lose their grants.
    SetRequestMailbox(Mailbox),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryWire {
    v: u32,
    space: String,
    n: u64,
    prev: String,
    term: u64,
    signed_at: i64,
    event: Event,
}

/// What a standby device signs to agree to be the backup owner (Amendment A1.1). It names no
/// chain position, so it can be signed before the device is a member.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StatementWire {
    space: String,
    /// The steward's space identity and the standby's, in base64url.
    steward: String,
    standby: String,
    /// The steward's term: a statement names one term, so it is never used in another.
    term: u64,
    signed_at: i64,
    expires_at: i64,
}

/// A standby statement, signed by the standby device's space identity `me`, for the space's
/// steward `steward` in its term `term`. It lives from `signed_at` to `expires_at`, at most
/// 7 days. Its expiry is checked at the `SetStandby`'s `signed_at`, which the steward sets:
/// the steward is trusted not to back-date one to use a lapsed statement within its term.
pub fn standby_statement(
    me: &DeviceKeys,
    space: &SpaceId,
    steward: &PublicIdentity,
    term: u64,
    signed_at: i64,
    expires_at: i64,
) -> Result<SignedMessage> {
    let value = serde_json::to_value(StatementWire {
        space: b64::encode(&space.0),
        steward: b64::encode(&steward.to_bytes()),
        standby: b64::encode(&me.public().to_bytes()),
        term,
        signed_at,
        expires_at,
    })
    .map_err(|_| bad("encode standby statement"))?;
    let mut bytes = STANDBY_LABEL.to_vec();
    bytes.extend(canonical_json(&value).map_err(|_| bad("encode standby statement"))?);
    Ok(SignedMessage {
        signature: b64::encode(&me.sign(&bytes)),
        bytes: b64::encode(&bytes),
    })
}

fn read_wire(bytes: &[u8]) -> Result<EntryWire> {
    let json = bytes
        .strip_prefix(ENTRY_PREFIX)
        .ok_or(SyncError::Protocol("not a space chain entry"))?;
    let wire: EntryWire =
        serde_json::from_slice(json).map_err(|_| SyncError::Protocol("unreadable space entry"))?;
    if wire.v != CHAIN_VERSION {
        return Err(SyncError::Protocol("unknown space chain version"));
    }
    Ok(wire)
}

/// One signed entry, as it travels and is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The exact signed bytes.
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

impl Entry {
    /// SHA-256 of the bytes and the signature: what the next entry's `prev` names and what a
    /// change's `head` names.
    pub fn hash(&self) -> [u8; 32] {
        let mut input = self.bytes.clone();
        input.extend_from_slice(&self.signature);
        let mut h = [0u8; 32];
        h.copy_from_slice(digest(&SHA256, &input).as_ref());
        h
    }

    /// What this entry says, read without checking it.
    pub fn event(&self) -> Result<Event> {
        Ok(read_wire(&self.bytes)?.event)
    }

    /// The position this entry claims, read without checking it.
    pub fn position(&self) -> Result<u64> {
        Ok(read_wire(&self.bytes)?.n)
    }

    /// When its signer says it signed it, in milliseconds; read without checking it.
    pub fn signed_at(&self) -> Result<i64> {
        Ok(read_wire(&self.bytes)?.signed_at)
    }
}

/// What the chain says about one member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub role: Role,
    pub removed: bool,
}

/// What the chain says about one member device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    /// Its space identity.
    pub keys: PublicIdentity,
    pub kind: DeviceKind,
    pub member: MemberId,
    pub mailbox: Mailbox,
    /// `Some(last accepted seq)` once removed.
    pub removed: Option<u64>,
    /// The position of the entry that added it.
    pub added_at: u64,
}

/// An entry that lowered what a device's later changes may do (§8): a `SetRole` of its
/// member, or its removal. Changes after `last_seq` are judged under `role`; `None` means
/// removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutoffAt {
    pub pos: u64,
    pub last_seq: u64,
    pub role: Option<Role>,
}

/// A backup owner designation, as `SetStandby` wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Designation {
    device: DeviceId,
    /// The position of the `SetStandby`, and the term it was written in.
    pos: u64,
    term: u64,
}

#[derive(Clone, Debug)]
struct State {
    /// The steward of the current term.
    steward: DeviceId,
    /// Every term's steward identity, by term.
    stewards: Vec<PublicIdentity>,
    term: u64,
    epoch: u32,
    members: BTreeMap<MemberId, Member>,
    devices: BTreeMap<DeviceId, Device>,
    /// A removal was written and the key isn't rotated yet.
    must_rotate: bool,
    /// The position of the entry being applied.
    at: u64,
    /// Each member's role from each position on; `None` once removed.
    roles: BTreeMap<MemberId, Vec<(u64, Option<Role>)>>,
    /// Each device's cutoffs, in chain order.
    cutoffs: BTreeMap<DeviceId, Vec<CutoffAt>>,
    /// The hashes of the requests entries answer.
    answered: BTreeSet<[u8; 32]>,
    /// The nonce last applied for each request kind and target (`replaces`, §3).
    applied: BTreeMap<(String, String), [u8; 16]>,
    /// The marks dismissed (A2.3), by request hash, with the steward devices that did it: a
    /// dismissal by a mark's own target ends nothing, so a later steward may dismiss it too.
    dismissed: BTreeMap<[u8; 32], BTreeSet<DeviceId>>,
    /// Every nonce an answer applied, whoever signed it: a nonce answers once, so a request
    /// can't take over another's nonce to bring back a `replaces` that was superseded.
    nonces: BTreeSet<[u8; 16]>,
    /// The last `SetStandby` that named a device, until one clears it.
    standby: Option<Designation>,
    /// After a `Takeover` with reason `lost`: the old steward device, which the next entry
    /// removes.
    must_remove: Option<DeviceId>,
    request_mailbox: Option<Mailbox>,
    /// Every request mailbox named before, which is never named again: going back to an old
    /// one would bring back the grants of devices removed since.
    old_request_mailboxes: Vec<Mailbox>,
    /// A removal was rotated, and the request mailbox is still the one removed devices hold
    /// grants for: the next entry names a new one (§3).
    must_renew_mailbox: bool,
}

/// A checked space chain.
#[derive(Clone, Debug)]
pub struct Chain {
    entries: Vec<Entry>,
    hashes: Vec<[u8; 32]>,
    space: SpaceId,
    st: State,
    /// The hashes of entries in branches this device voided (A1.4), with the position of the
    /// last entry the branches share. Kept by the device, not read from the entries
    /// ([`Chain::note_voided`]).
    voided: BTreeMap<[u8; 32], u64>,
    /// For each entry, the backup owner that stood after it ([`Chain::standby`]): who may
    /// sign a `Takeover` at the next position, known without a replay.
    stood: Vec<Option<DeviceId>>,
}

/// How a race at one position ended ([`super::takeover::settle_race`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Race {
    /// The held entry won; the chain is unchanged.
    Kept,
    /// The new entry won: these entries, from the race's position on, are void, and the
    /// branches share the entries up to `base`.
    Won { voided: Vec<Entry>, base: u64 },
}

/// What a different entry at a held position is.
enum Rival {
    Fork,
    Race,
}

fn is_takeover(entry: &Entry) -> bool {
    matches!(entry.event(), Ok(Event::Takeover(_)))
}

fn bad(what: &'static str) -> SyncError {
    SyncError::Protocol(what)
}

fn parse_identity(text: &str) -> Result<PublicIdentity> {
    let b = b64::decode_array::<64>(text).ok_or(bad("bad space identity"))?;
    Ok(PublicIdentity::from_bytes(&b))
}

fn parse_kind(text: &str) -> Result<DeviceKind> {
    match text {
        "desktop" => Ok(DeviceKind::Desktop),
        "phone" => Ok(DeviceKind::Phone),
        "node" => Ok(DeviceKind::Node),
        _ => Err(bad("bad device kind")),
    }
}

fn kind_text(kind: DeviceKind) -> &'static str {
    dn_sync::transport::kind_name(kind)
}

/// Device ids are written in lowercase hex; any other spelling is refused, so one device has
/// one spelling in signed bytes.
fn parse_device(text: &str) -> Result<DeviceId> {
    DeviceId::from_hex(text)
        .filter(|d| d.to_hex() == text)
        .ok_or(bad("bad device id"))
}

fn parse_member(text: &str) -> Result<MemberId> {
    MemberId::from_hex(text).ok_or(bad("bad member id"))
}

fn parse_hash(text: &str) -> Result<[u8; 32]> {
    b64::decode_array::<32>(text).ok_or(bad("bad hash"))
}

/// A co-signature as a `Takeover` carries it.
fn read_cosign(m: &SignedMessage) -> Result<super::standby::SignedCosign> {
    Ok(super::standby::SignedCosign {
        bytes: b64::decode(&m.bytes).ok_or(bad("bad co-signature"))?,
        signature: sig64(&m.signature)?,
    })
}

fn sig64(text: &str) -> Result<[u8; 64]> {
    b64::decode_array::<64>(text).ok_or(bad("bad signature"))
}

fn check_answer(answer: Option<&Answer>) -> Result<()> {
    if let Some(a) = answer {
        parse_hash(&a.request)?;
        b64::decode_array::<16>(&a.nonce).ok_or(bad("bad request nonce"))?;
    }
    Ok(())
}

fn check_name(name: &str) -> Result<()> {
    if clean_name(name)? != name {
        return Err(SyncError::BadName);
    }
    Ok(())
}

fn wrap_info(space: &SpaceId, epoch: u32) -> Vec<u8> {
    let mut info = WRAP_INFO.to_vec();
    info.extend_from_slice(&space.0);
    info.extend_from_slice(&epoch.to_be_bytes());
    info
}

/// Wraps `key` to `to` with HPKE.
fn wrap(space: &SpaceId, key: &GroupKey, to: &PublicIdentity) -> Result<Wrapped> {
    let id = to.id();
    let sealed = seal_to_device(to, &wrap_info(space, key.epoch), &id.0, key.bytes())?;
    Ok(Wrapped {
        device: id.to_hex(),
        enc: b64::encode(&sealed.enc),
        ciphertext: b64::encode(&sealed.ciphertext),
    })
}

fn unwrap(space: &SpaceId, epoch: u32, w: &Wrapped, me: &DeviceKeys) -> Result<GroupKey> {
    if parse_device(&w.device)? != me.id() {
        return Err(bad("that key isn't wrapped to this device"));
    }
    let sealed = Sealed {
        enc: b64::decode(&w.enc).ok_or(bad("bad wrapped key"))?,
        ciphertext: b64::decode(&w.ciphertext).ok_or(bad("bad wrapped key"))?,
    };
    let plain = Zeroizing::new(open_from(
        me,
        &wrap_info(space, epoch),
        &me.id().0,
        &sealed,
    )?);
    if plain.len() != 32 {
        return Err(bad("bad wrapped key"));
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    bytes.copy_from_slice(&plain);
    Ok(GroupKey::from_bytes(epoch, &bytes))
}

/// What the target of a `Handover` signs: the label, the space, the new term, the hash of the
/// entry before the `Handover` and the target's device id, all of fixed length.
fn accept_bytes(space: &SpaceId, term: u64, based_on: &[u8; 32], to: DeviceId) -> Vec<u8> {
    let mut out = HANDOVER_LABEL.to_vec();
    out.extend_from_slice(&space.0);
    out.extend_from_slice(&term.to_be_bytes());
    out.extend_from_slice(based_on);
    out.extend_from_slice(&to.0);
    out
}

fn entry_info(space: &SpaceId) -> Vec<u8> {
    let mut info = ENTRY_INFO.to_vec();
    info.extend_from_slice(&space.0);
    info
}

/// Seals an entry to one device's space identity for the trip (§3).
pub fn seal_entry(space: &SpaceId, entry: &Entry, to: &PublicIdentity) -> Result<Sealed> {
    let mut plain = entry.bytes.clone();
    plain.extend_from_slice(&entry.signature);
    seal_to_device(to, &entry_info(space), &to.id().0, &plain)
}

/// Opens an entry sealed to `me` for `space`. The entry is still to be checked by
/// [`Chain::append`].
pub fn open_entry(space: &SpaceId, me: &DeviceKeys, sealed: &Sealed) -> Result<Entry> {
    let plain = open_from(me, &entry_info(space), &me.id().0, sealed)?;
    let split = plain
        .len()
        .checked_sub(64)
        .ok_or(bad("a sealed entry is too short"))?;
    let mut signature = [0u8; 64];
    signature.copy_from_slice(&plain[split..]);
    Ok(Entry {
        bytes: plain[..split].to_vec(),
        signature,
    })
}

impl Chain {
    /// Checks a whole chain from another device, from its first entry. `steward` is the
    /// steward this device pinned when it joined (the invitation's, or its own key for the
    /// space's creator); a chain started by any other key is refused. Later stewards come
    /// from `Handover` entries. **A `Takeover` in it is refused:** this device follows one
    /// only through [`super::takeover::follow`], after its own checks and wait. New entries go
    /// through [`Chain::append`].
    pub fn from_entries(entries: &[Entry], steward: &PublicIdentity) -> Result<Self> {
        if entries.iter().any(is_takeover) {
            return Err(bad(
                "a takeover in a chain from another device: it is followed one entry at a time",
            ));
        }
        Self::from_stored(entries, steward)
    }

    /// [`Chain::from_entries`] for a chain this device checked and stored itself, or a part
    /// of one: **a `Takeover` in it is taken as followed**, since this device followed it
    /// ([`super::takeover::follow`]).
    pub(crate) fn from_stored(entries: &[Entry], steward: &PublicIdentity) -> Result<Self> {
        let first = entries.first().ok_or(bad("empty space chain"))?;
        let wire = read_wire(&first.bytes)?;
        let Event::Create(c) = &wire.event else {
            return Err(bad("a space chain starts with Create"));
        };
        let created_by = parse_identity(&c.steward)?;
        if created_by != *steward {
            return Err(SyncError::StewardMismatch);
        }
        let space = dn_sync::change::GroupId(
            b64::decode_array::<16>(&wire.space).ok_or(bad("bad space id"))?,
        );
        let mut chain = Self {
            entries: Vec::new(),
            hashes: Vec::new(),
            space,
            st: State {
                steward: created_by.id(),
                stewards: vec![created_by],
                term: 0,
                epoch: 0,
                members: BTreeMap::new(),
                devices: BTreeMap::new(),
                must_rotate: false,
                at: 0,
                roles: BTreeMap::new(),
                cutoffs: BTreeMap::new(),
                answered: BTreeSet::new(),
                applied: BTreeMap::new(),
                nonces: BTreeSet::new(),
                dismissed: BTreeMap::new(),
                standby: None,
                must_remove: None,
                request_mailbox: None,
                old_request_mailboxes: Vec::new(),
                must_renew_mailbox: false,
            },
            voided: BTreeMap::new(),
            stood: Vec::new(),
        };
        for (i, entry) in entries.iter().enumerate() {
            // In order and once each: a repeat would be a no-op, so it is refused here.
            if read_wire(&entry.bytes)?.n != i as u64 {
                return Err(bad("space entries out of order"));
            }
            chain.append_entry(entry.clone(), true)?;
        }
        Ok(chain)
    }

    /// Adds the next entry. An entry already held is a no-op; a different one at a held
    /// position is a fork only if the same key signed both and it would have been accepted
    /// there, and a race if one is a `Takeover` ([`Chain::conflict`]). The chain is left as
    /// it was if any check fails. A `Takeover` is refused here: it is followed only after the
    /// device's own wait ([`super::takeover::follow`]).
    pub fn append(&mut self, entry: Entry) -> Result<()> {
        self.append_entry(entry, false)
    }

    pub(crate) fn append_entry(&mut self, entry: Entry, takeover: bool) -> Result<()> {
        let wire = read_wire(&entry.bytes)?;
        if !takeover && matches!(wire.event, Event::Takeover(_)) {
            return Err(bad(
                "a takeover is followed only after this device's own 24-hour wait",
            ));
        }
        if wire.space != b64::encode(&self.space.0) {
            return Err(bad("an entry of another space"));
        }
        let n = usize::try_from(wire.n).map_err(|_| bad("bad chain position"))?;
        if n < self.entries.len() {
            return if self.entries[n] == entry {
                Ok(())
            } else {
                Err(self.conflict(n, entry))
            };
        }
        let signer = self.signer(&wire, self.st.stewards[self.st.stewards.len() - 1])?;
        signer.verify_strict(&entry.bytes, &entry.signature)?;
        if n != self.entries.len() || n >= MAX_ENTRIES {
            return Err(bad("space entry out of order"));
        }
        let prev = self.hashes.last().copied();
        if wire.prev != prev.map(|h| b64::encode(&h)).unwrap_or_default() {
            return Err(SyncError::ForkedChain);
        }
        let before = self.st.clone();
        match self.apply(&wire, prev) {
            Ok(()) => {
                // An entry this device voided once and holds again is judged as any other.
                self.voided.remove(&entry.hash());
                self.hashes.push(entry.hash());
                self.entries.push(entry);
                self.stood.push(self.standby().map(|(d, _)| d));
                Ok(())
            }
            Err(e) => {
                self.st = before;
                Err(e)
            }
        }
    }

    /// What a different entry at the held position `n` is. Its signer is found and checked
    /// first, so junk costs one verification and only a signed entry costs a replay: the
    /// steward of the term of the entry before `n`, or, for a `Takeover`, a device a
    /// `SetStandby` named, with the next term and the entry before `n` as its `based_on`.
    /// Then it must pass every check against the chain as it stood there. Signed by the same
    /// key as the held entry, it is a fork ([`SyncError::ForkedChain`]); an old-steward entry
    /// and a `Takeover` are a race ([`SyncError::StewardRace`], [`super::takeover::settle_race`]).
    /// Anything else is refused with its own error.
    ///
    /// A former steward's key still signs for the positions of its own term: misused after a
    /// handover, it can stop devices by forking its own history, as any steward key can.
    fn conflict(&self, n: usize, entry: Entry) -> SyncError {
        match self.rival(n, &entry) {
            Ok(Rival::Fork) => SyncError::ForkedChain,
            Ok(Rival::Race) => SyncError::StewardRace,
            Err(e) => e,
        }
    }

    fn rival(&self, n: usize, entry: &Entry) -> Result<Rival> {
        let signer = self.signer_at(n, entry)?;
        signer.verify_strict(&entry.bytes, &entry.signature)?;
        let same = signer == self.signer_at(n, &self.entries[n])?;
        if n == 0 {
            return Ok(Rival::Fork);
        }
        let mut before = Chain::from_stored(&self.entries[..n], &self.st.stewards[0])?;
        match before.append_entry(entry.clone(), true) {
            Ok(()) => {}
            Err(SyncError::ForkedChain) => {
                return Err(bad("an entry that doesn't follow the one before it"));
            }
            Err(e) => return Err(e),
        }
        if same {
            Ok(Rival::Fork)
        } else if is_takeover(entry) != is_takeover(&self.entries[n]) {
            Ok(Rival::Race)
        } else {
            Err(bad("two entries at one place signed by different keys"))
        }
    }

    /// Who must have signed `entry` at the held position `n`, from cheap checks only.
    fn signer_at(&self, n: usize, entry: &Entry) -> Result<PublicIdentity> {
        let wire = read_wire(&entry.bytes)?;
        let term = match n.checked_sub(1) {
            None => 0,
            Some(p) => read_wire(&self.entries[p].bytes)?.term,
        };
        match &wire.event {
            Event::Takeover(t) => {
                let id = parse_device(&t.new_steward)?;
                let follows = n
                    .checked_sub(1)
                    .is_some_and(|p| parse_hash(&t.based_on).ok() == Some(self.hashes[p]));
                // The backup owner that stood after the entry before `n`.
                let stood = n.checked_sub(1).and_then(|p| self.stood[p]) == Some(id);
                if !follows || Some(wire.term) != term.checked_add(1) || !stood {
                    return Err(bad("a takeover by no backup owner of that place"));
                }
                Ok(self.st.devices[&id].keys)
            }
            _ => usize::try_from(term)
                .ok()
                .and_then(|t| self.st.stewards.get(t))
                .copied()
                .ok_or(bad("a held entry names an unknown term")),
        }
    }

    /// The cheap checks on an entry at a held position, or just past the head, before any
    /// replay: it is signed by the key that may sign there. For a `Takeover`, the backup
    /// owner that stood after the entry before it, at the next term, naming that entry; for
    /// anything else, the steward of the term before it.
    pub(crate) fn check_signer(&self, entry: &Entry) -> Result<()> {
        let n = usize::try_from(read_wire(&entry.bytes)?.n).map_err(|_| bad("bad position"))?;
        if n == 0 || n > self.entries.len() {
            return Err(bad(
                "an entry past this device's head: fetch the chain first",
            ));
        }
        let signer = self.signer_at(n, entry)?;
        signer.verify_strict(&entry.bytes, &entry.signature)
    }

    /// Settles a race at one position ([`SyncError::StewardRace`]) between the held entry and
    /// `entry`, an old-steward entry: see [`super::takeover::follow`] for a `Takeover`. The
    /// rules decide from signed data and `t_time` (A1.4):
    ///
    /// | Case | Winner |
    /// |---|---|
    /// | The `Takeover` is co-signed, with reason `lost` | the `Takeover` |
    /// | The old-steward entry removes the standby's device or member, demotes its member below owner, clears the designation or names another device; or, with reason `offline`, is a `Handover` | the old-steward entry |
    /// | Else, with no co-signature and reason `offline`, it is signed before the `Takeover`'s time (`t_time`) | the old-steward entry |
    /// | Else | the `Takeover` |
    ///
    /// If `entry` wins, the held branch from that position on is void, and the voided
    /// entries come back for the device to keep their cutoffs standing
    /// ([`super::takeover::keep_voided`]).
    pub(crate) fn settle_race(&mut self, entry: Entry, t_time: i64) -> Result<Race> {
        if is_takeover(&entry) {
            return Err(bad(
                "a takeover is followed only after this device's own 24-hour wait",
            ));
        }
        self.race(entry, t_time)
    }

    /// `t_time` is when the `Takeover` counts as signed on this device: no earlier than its
    /// own `signed_at` ([`super::takeover`] makes it later, from this device's first sight).
    pub(crate) fn race(&mut self, entry: Entry, t_time: i64) -> Result<Race> {
        let n = usize::try_from(read_wire(&entry.bytes)?.n).map_err(|_| bad("bad position"))?;
        if n >= self.entries.len() || self.entries[n] == entry {
            return Err(bad("not a race: nothing else is held at that place"));
        }
        if let Rival::Fork = self.rival(n, &entry)? {
            return Err(SyncError::ForkedChain);
        }
        let before = Chain::from_stored(&self.entries[..n], &self.st.stewards[0])?;
        let held = &self.entries[n];
        let incoming = is_takeover(&entry);
        let (t, e) = if incoming {
            (&entry, held)
        } else {
            (held, &entry)
        };
        if takeover_wins(&before, t, e, t_time)? != incoming {
            return Ok(Race::Kept);
        }
        let base = n as u64 - 1;
        let mut next = before;
        next.append_entry(entry, true)?;
        let voided = self.entries[n..].to_vec();
        next.voided = std::mem::take(&mut self.voided);
        for v in &voided {
            next.voided.insert(v.hash(), base);
        }
        *self = next;
        Ok(Race::Won { voided, base })
    }

    /// The chain up to, not including, position `n`: the chain as a claim based on entry
    /// `n - 1` found it.
    pub(crate) fn prefix(&self, n: usize) -> Result<Chain> {
        Chain::from_stored(&self.entries[..n], &self.st.stewards[0])
    }

    /// For an entry in a branch this device voided, the position of the last entry the
    /// branches share: a change whose `head` is that entry is judged there (A1.4).
    pub fn voided_base(&self, hash: &[u8; 32]) -> Option<u64> {
        self.voided.get(hash).copied()
    }

    /// Keeps that the entry with this hash was voided, sharing the chain up to `base`: what a
    /// device restores from its own records after loading the chain.
    pub fn note_voided(&mut self, hash: [u8; 32], base: u64) {
        self.voided.insert(hash, base);
    }

    /// Who must have signed `wire`: the steward of the term before it (`steward`), a
    /// `Handover` included; for a `Takeover`, the backup owner that stands at the head.
    fn signer(&self, wire: &EntryWire, steward: PublicIdentity) -> Result<PublicIdentity> {
        match &wire.event {
            Event::Takeover(t) => {
                let id = parse_device(&t.new_steward)?;
                if self.standby().map(|(d, _)| d) != Some(id) {
                    return Err(bad("a takeover by the backup owner that stands"));
                }
                Ok(self.st.devices[&id].keys)
            }
            _ => Ok(steward),
        }
    }

    fn apply(&mut self, wire: &EntryWire, prev: Option<[u8; 32]>) -> Result<()> {
        let first = wire.n == 0;
        if first && (!wire.prev.is_empty() || wire.term != 0) {
            return Err(bad("bad first space entry"));
        }
        if !matches!(wire.event, Event::Handover(_) | Event::Takeover(_))
            && wire.term != self.st.term
        {
            return Err(bad("an entry names another steward term"));
        }
        // A `Takeover` comes when the steward is gone, maybe between a removal and its
        // rotation: the new steward rotates next (A1.3), and the `Takeover` names a new
        // request mailbox itself.
        if self.st.must_rotate
            && !matches!(
                wire.event,
                Event::RemoveDevice(_)
                    | Event::RemoveMember(_)
                    | Event::Rotate(_)
                    | Event::Takeover(_)
            )
        {
            return Err(bad("a removal is followed by a rotation"));
        }
        if let Some(old) = self.st.must_remove {
            let removes = matches!(&wire.event,
                Event::RemoveDevice(r) if parse_device(&r.device).ok() == Some(old));
            if !removes {
                return Err(bad(
                    "after a takeover from a lost steward, its device is removed first",
                ));
            }
        }
        if self.st.must_renew_mailbox
            && !matches!(wire.event, Event::SetRequestMailbox(_) | Event::Takeover(_))
        {
            return Err(bad(
                "after a removal and its rotation, the steward names a new request mailbox",
            ));
        }
        self.st.at = wire.n;
        let applied = match (&wire.event, prev) {
            (Event::Create(c), None) => self.apply_create(c),
            (Event::Create(_), Some(_)) => Err(bad("Create only starts a space chain")),
            (_, None) => Err(bad("a space chain starts with Create")),
            (Event::AddMember(a), Some(_)) => self.apply_add_member(a),
            (Event::AddDevice(a), Some(_)) => self.apply_add_device(a),
            (Event::SetRole(s), Some(_)) => self.apply_set_role(s),
            (Event::RemoveDevice(r), Some(_)) => self.apply_remove_device(r),
            (Event::RemoveMember(r), Some(_)) => self.apply_remove_member(r),
            (Event::Rotate(r), Some(_)) => self.apply_rotate(r),
            (Event::Checkpoint(c), Some(_)) => self.apply_checkpoint(c),
            (Event::Handover(h), Some(prev)) => self.apply_handover(wire.term, &prev, h),
            (Event::SetStandby(s), Some(_)) => self.apply_set_standby(s, wire.signed_at),
            (Event::StandbyStop(s), Some(_)) => parse_hash(&s.claim).map(|_| ()),
            (Event::Takeover(t), Some(prev)) => {
                self.apply_takeover(wire.term, &prev, wire.signed_at, t)
            }
            (Event::DismissRemoval(d), Some(_)) => self.apply_dismiss(d),
            (Event::SetRequestMailbox(m), Some(_)) => {
                m.owner()?;
                if self.st.request_mailbox.as_ref() == Some(m)
                    || self.st.old_request_mailboxes.contains(m)
                {
                    return Err(bad("a request mailbox is never named twice"));
                }
                if let Some(old) = self.st.request_mailbox.replace(m.clone()) {
                    self.st.old_request_mailboxes.push(old);
                }
                self.st.must_renew_mailbox = false;
                Ok(())
            }
        };
        applied?;
        self.note_answer(&wire.event)
    }

    /// A2.3: the steward dismisses urgent removal marks (by their requests' hashes). Whether
    /// a mark is against the steward that dismisses it is the device's check: the chain
    /// doesn't hold marks ([`Chain::dismissed_by`]).
    fn apply_dismiss(&mut self, d: &DismissRemoval) -> Result<()> {
        if d.reason.is_empty()
            || d.reason.len() > 32
            || !d
                .reason
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(bad("a dismissal's reason is a short code"));
        }
        if d.targets.is_empty() || d.targets.len() > 256 {
            return Err(bad("a dismissal names 1 to 256 marks"));
        }
        let mut named = BTreeSet::new();
        for t in &d.targets {
            if !named.insert(parse_hash(t)?) {
                return Err(bad("a dismissal names each mark once"));
            }
        }
        // A mark this steward dismissed before is skipped: the dismissal stands either way.
        for hash in named {
            self.st
                .dismissed
                .entry(hash)
                .or_default()
                .insert(self.st.steward);
        }
        Ok(())
    }

    /// A1.1: names or clears the backup owner. The standby is a current desktop or Node of
    /// another owner than the steward's, and agreed: its statement is signed by it, names
    /// this space, the current steward and itself, and was valid at this entry's `signed_at`.
    fn apply_set_standby(&mut self, s: &SetStandby, signed_at: i64) -> Result<()> {
        check_answer(s.answers.as_ref())?;
        let (Some(standby), Some(statement)) = (&s.standby, &s.statement) else {
            if s.standby.is_some() || s.statement.is_some() {
                return Err(bad("a backup owner is named with its statement"));
            }
            self.st.standby = None;
            return Ok(());
        };
        let id = parse_device(standby)?;
        self.check_standby(id, statement, Some(signed_at))?;
        self.st.standby = Some(Designation {
            device: id,
            pos: self.st.at,
            term: self.st.term,
        });
        Ok(())
    }

    /// Whether `device` may be named the backup owner with `statement` (A1.1): a current
    /// desktop or Node of another owner than the steward's, whose statement, in canonical
    /// form, is signed by it and names this space, the current steward and its term, and
    /// itself, and lives at most 7 days. With `at`, the statement must also be valid then: a `SetStandby`'s
    /// `signed_at`. The steward's request check runs it without a time.
    pub fn check_standby(
        &self,
        device: DeviceId,
        statement: &SignedMessage,
        at: Option<i64>,
    ) -> Result<()> {
        let d = self.current_device(device)?;
        let keys = d.keys;
        if d.kind == DeviceKind::Phone
            || self.current_member(d.member)?.role != Role::Owner
            || d.member == self.steward_member()
        {
            return Err(bad(
                "the backup owner is a desktop or Node of another owner than the steward",
            ));
        }
        let bytes = b64::decode(&statement.bytes).ok_or(bad("bad standby statement"))?;
        keys.verify_strict(&bytes, &sig64(&statement.signature)?)?;
        let json = bytes
            .strip_prefix(STANDBY_LABEL)
            .ok_or(bad("not a standby statement"))?;
        let value: serde_json::Value =
            serde_json::from_slice(json).map_err(|_| bad("unreadable standby statement"))?;
        if canonical_json(&value).ok().as_deref() != Some(json) {
            return Err(bad("a standby statement not in canonical JSON"));
        }
        let w: StatementWire =
            serde_json::from_value(value).map_err(|_| bad("unreadable standby statement"))?;
        let steward = self.st.stewards[self.st.stewards.len() - 1];
        if w.space != b64::encode(&self.space.0)
            || w.steward != b64::encode(&steward.to_bytes())
            || w.standby != b64::encode(&keys.to_bytes())
            || w.term != self.st.term
        {
            return Err(bad(
                "a standby statement names this space, its steward and the standby",
            ));
        }
        let lifetime = w.expires_at.checked_sub(w.signed_at);
        if lifetime.is_none_or(|l| l <= 0 || l > MAX_STATEMENT_MS)
            || at.is_some_and(|t| t < w.signed_at || t > w.expires_at)
        {
            return Err(bad("a standby statement valid when the entry was signed"));
        }
        Ok(())
    }

    /// Keeps what an answering entry says: the request's hash, and the nonce it applied for
    /// the request's kind and target. An invitation is answered by its `AddMember`.
    fn note_answer(&mut self, event: &Event) -> Result<()> {
        let (answer, scope) = match event {
            Event::AddMember(a) => (&a.answers, None),
            Event::AddDevice(a) => (&a.answers, Some(("add_device", a.keys.clone()))),
            Event::SetRole(s) => (&s.answers, Some(("set_role", s.member.clone()))),
            Event::RemoveDevice(r) => (&r.answers, Some(("remove_device", r.device.clone()))),
            Event::RemoveMember(r) => (&r.answers, Some(("remove_member", r.member.clone()))),
            Event::Rotate(r) => (&r.answers, Some(("rotate", String::new()))),
            Event::SetStandby(s) => (&s.answers, Some(("set_standby", String::new()))),
            _ => return Ok(()),
        };
        let Some(answer) = answer else {
            return Ok(());
        };
        let hash = parse_hash(&answer.request)?;
        if !self.st.answered.insert(hash) {
            return Err(bad("an entry answers a request already answered"));
        }
        let nonce = b64::decode_array::<16>(&answer.nonce).ok_or(bad("bad request nonce"))?;
        if !self.st.nonces.insert(nonce) {
            return Err(bad("an entry applies a request nonce already applied"));
        }
        if let Some((kind, target)) = scope {
            self.st.applied.insert((kind.to_owned(), target), nonce);
        }
        Ok(())
    }

    fn apply_create(&mut self, c: &Create) -> Result<()> {
        let keys = parse_identity(&c.steward)?;
        let kind = parse_kind(&c.kind)?;
        if kind == DeviceKind::Phone {
            return Err(bad("the steward is a desktop or a Node"));
        }
        c.mailbox.owner()?;
        check_name(&c.owner_name)?;
        let owner = parse_member(&c.owner)?;
        if parse_device(&c.key.device)? != keys.id() {
            return Err(bad("Create carries epoch 0's key for the steward"));
        }
        self.st.members.insert(
            owner,
            Member {
                name: c.owner_name.clone(),
                role: Role::Owner,
                removed: false,
            },
        );
        self.st.devices.insert(
            keys.id(),
            Device {
                keys,
                kind,
                member: owner,
                mailbox: c.mailbox.clone(),
                removed: None,
                added_at: 0,
            },
        );
        self.st.roles.insert(owner, vec![(0, Some(Role::Owner))]);
        Ok(())
    }

    fn apply_add_member(&mut self, a: &AddMember) -> Result<()> {
        check_answer(a.answers.as_ref())?;
        check_name(&a.name)?;
        let id = parse_member(&a.member)?;
        if self.st.members.contains_key(&id) {
            return Err(bad("that member id is already used"));
        }
        self.st.members.insert(
            id,
            Member {
                name: a.name.clone(),
                role: a.role,
                removed: false,
            },
        );
        self.st.roles.insert(id, vec![(self.st.at, Some(a.role))]);
        Ok(())
    }

    fn apply_add_device(&mut self, a: &AddDevice) -> Result<()> {
        check_answer(a.answers.as_ref())?;
        let keys = parse_identity(&a.keys)?;
        // A device id or signing key is used once in a space, so a removed device can't come
        // back under its old keys.
        self.check_new_device(&keys)?;
        let member = parse_member(&a.member)?;
        self.current_member(member)?;
        a.mailbox.owner()?;
        if a.epoch != self.st.epoch || parse_device(&a.key.device)? != keys.id() {
            return Err(bad("AddDevice carries the current key for that device"));
        }
        self.st.devices.insert(
            keys.id(),
            Device {
                keys,
                kind: parse_kind(&a.kind)?,
                member,
                mailbox: a.mailbox.clone(),
                removed: None,
                added_at: self.st.at,
            },
        );
        Ok(())
    }

    fn apply_set_role(&mut self, s: &SetRole) -> Result<()> {
        check_answer(s.answers.as_ref())?;
        let id = parse_member(&s.member)?;
        let current = self.current_member(id)?.role;
        if current == s.role {
            return Err(bad("SetRole changes the role"));
        }
        if id == self.steward_member() {
            return Err(bad(
                "the steward's member can't be demoted; hand the steward role over first",
            ));
        }
        self.check_cutoffs(id, &s.cutoffs)?;
        if let Some(m) = self.st.members.get_mut(&id) {
            m.role = s.role;
        }
        // A demotion voids a designation for good: being made an owner again doesn't bring
        // it back (A1.1).
        if s.role != Role::Owner
            && self
                .st
                .standby
                .is_some_and(|d| self.st.devices[&d.device].member == id)
        {
            self.st.standby = None;
        }
        self.record(id, Some(s.role), &s.cutoffs)
    }

    /// Keeps a role change or removal of `member` for the verdicts (§8).
    fn record(&mut self, member: MemberId, role: Option<Role>, cutoffs: &[Cutoff]) -> Result<()> {
        let at = self.st.at;
        self.st.roles.entry(member).or_default().push((at, role));
        for c in cutoffs {
            self.cut(parse_device(&c.device)?, c.last_seq, role);
        }
        Ok(())
    }

    fn cut(&mut self, device: DeviceId, last_seq: u64, role: Option<Role>) {
        let pos = self.st.at;
        self.st.cutoffs.entry(device).or_default().push(CutoffAt {
            pos,
            last_seq,
            role,
        });
    }

    fn apply_remove_device(&mut self, r: &RemoveDevice) -> Result<()> {
        check_answer(r.answers.as_ref())?;
        let id = parse_device(&r.device)?;
        self.current_device(id)?;
        if id == self.st.steward {
            return Err(bad(
                "the steward device can't be removed; hand the steward role over first",
            ));
        }
        self.current_device(parse_device(&r.requested_by)?)?;
        if let Some(d) = self.st.devices.get_mut(&id) {
            d.removed = Some(r.last_seq);
        }
        if self.st.must_remove == Some(id) {
            self.st.must_remove = None;
        }
        self.cut(id, r.last_seq, None);
        self.st.must_rotate = true;
        Ok(())
    }

    fn apply_remove_member(&mut self, r: &RemoveMember) -> Result<()> {
        check_answer(r.answers.as_ref())?;
        let id = parse_member(&r.member)?;
        self.current_member(id)?;
        if id == self.steward_member() {
            return Err(bad(
                "the steward's member can't be removed; hand the steward role over first",
            ));
        }
        self.current_device(parse_device(&r.requested_by)?)?;
        self.check_cutoffs(id, &r.cutoffs)?;
        for c in &r.cutoffs {
            if let Some(d) = self.st.devices.get_mut(&parse_device(&c.device)?) {
                d.removed = Some(c.last_seq);
            }
        }
        if let Some(m) = self.st.members.get_mut(&id) {
            m.removed = true;
        }
        self.record(id, None, &r.cutoffs)?;
        self.st.must_rotate = true;
        Ok(())
    }

    fn apply_rotate(&mut self, r: &Rotate) -> Result<()> {
        check_answer(r.answers.as_ref())?;
        if Some(r.epoch) != self.st.epoch.checked_add(1) {
            return Err(bad("epochs go up by one"));
        }
        let got = r
            .keys
            .iter()
            .map(|w| parse_device(&w.device))
            .collect::<Result<BTreeSet<_>>>()?;
        let want: BTreeSet<DeviceId> = self.current_devices().map(|(id, _)| id).collect();
        if got.len() != r.keys.len() || got != want {
            return Err(bad("a rotation covers exactly the current devices"));
        }
        self.st.epoch = r.epoch;
        if self.st.must_rotate && self.st.request_mailbox.is_some() {
            self.st.must_renew_mailbox = true;
        }
        self.st.must_rotate = false;
        Ok(())
    }

    fn apply_checkpoint(&mut self, c: &Checkpoint) -> Result<()> {
        parse_hash(&c.digest)?;
        let mut last: Option<DeviceId> = None;
        for v in &c.vector {
            let id = parse_device(&v.device)?;
            if last.is_some_and(|l| l >= id) || !self.st.devices.contains_key(&id) {
                return Err(bad(
                    "a checkpoint's vector names known devices, in order, once each",
                ));
            }
            last = Some(id);
        }
        Ok(())
    }

    fn apply_handover(&mut self, term: u64, prev: &[u8; 32], h: &Handover) -> Result<()> {
        if Some(term) != self.st.term.checked_add(1) {
            return Err(bad("a handover raises the term by one"));
        }
        if parse_hash(&h.based_on)? != *prev {
            return Err(bad("a handover names the entry before it"));
        }
        let to = parse_device(&h.to)?;
        if to == self.st.steward {
            return Err(bad("a handover names another device"));
        }
        let target = self.current_device(to)?;
        if target.kind == DeviceKind::Phone
            || self.current_member(target.member)?.role != Role::Owner
        {
            return Err(bad("the steward role goes to an owner's desktop or Node"));
        }
        let keys = target.keys;
        keys.verify_strict(
            &accept_bytes(&self.space, term, prev, to),
            &sig64(&h.accepted)?,
        )?;
        self.st.steward = to;
        self.st.stewards.push(keys);
        self.st.term = term;
        Ok(())
    }

    /// A1.3: the standby that stands takes over at the claim's `based_on` + 1. It signed the
    /// entry (checked by [`Chain::append`]) and the claim; the claim names this place, the
    /// old steward and its designation, and rests on a waiting request that still holds; the
    /// entry is signed 24 hours to 7 days after the claim; and the request mailbox is new.
    fn apply_takeover(
        &mut self,
        term: u64,
        prev: &[u8; 32],
        signed_at: i64,
        t: &Takeover,
    ) -> Result<()> {
        use super::standby;
        if Some(term) != self.st.term.checked_add(1) {
            return Err(bad("a takeover raises the term by one"));
        }
        if parse_hash(&t.based_on)? != *prev {
            return Err(bad("a takeover names the entry before it"));
        }
        let new = parse_device(&t.new_steward)?;
        let Some((standby, entry)) = self.standby() else {
            return Err(bad("a takeover with no backup owner standing"));
        };
        if new != standby || parse_hash(&t.standby_entry)? != entry {
            return Err(bad("a takeover by the backup owner that stands"));
        }
        let old = self.st.steward;
        if parse_device(&t.old_steward)? != old {
            return Err(bad("a takeover names the steward it replaces"));
        }
        let claim = standby::SignedClaim {
            bytes: b64::decode(&t.claim.bytes).ok_or(bad("bad claim"))?,
            signature: sig64(&t.claim.signature)?,
        };
        let keys = self.st.devices[&new].keys;
        keys.verify_strict(&claim.bytes, &claim.signature)?;
        let c = standby::read(&claim.bytes)?;
        if c.space != self.space
            || c.signer != new
            || c.standby_entry != entry
            || c.based_on != (*prev, self.st.at - 1)
            || c.old_steward != old
        {
            return Err(bad("a takeover's claim names this place"));
        }
        standby::waiting_ok(self, &c.waiting, c.signed_at).map_err(SyncError::Protocol)?;
        // The co-signature, on the chain at `based_on`: this one, before it changes.
        let cosign = t.cosign.as_ref().map(read_cosign).transpose()?;
        standby::check_cosign(self, &claim, &c, cosign.as_ref(), None).map_err(
            |why| match why {
                standby::Refused::Cosign(why) => bad(why),
                _ => bad("a takeover whose co-signature doesn't check out"),
            },
        )?;
        if signed_at < c.signed_at.saturating_add(standby::WAIT_MS)
            || signed_at > c.signed_at.saturating_add(standby::MAX_AGE_MS)
        {
            return Err(bad(
                "a takeover is signed 24 hours to 7 days after its claim",
            ));
        }
        // A co-signer dates its co-signature by its own clock: the takeover comes no sooner
        // than 24 hours after it, which every device reads from signed data (A1.4).
        if let Some(cs) = &cosign {
            let cosigned_at = standby::read_cosign(&cs.bytes)?.signed_at;
            if signed_at < cosigned_at.saturating_add(standby::WAIT_MS) {
                return Err(bad(
                    "a takeover is signed at least 24 hours after its co-signature",
                ));
            }
        }
        let m = &t.request_mailbox;
        m.owner()?;
        if self.st.request_mailbox.as_ref() == Some(m) || self.st.old_request_mailboxes.contains(m)
        {
            return Err(bad("a request mailbox is never named twice"));
        }
        if let Some(prior) = self.st.request_mailbox.replace(m.clone()) {
            self.st.old_request_mailboxes.push(prior);
        }
        self.st.must_renew_mailbox = false;
        self.st.steward = new;
        self.st.stewards.push(keys);
        self.st.term = term;
        self.st.standby = None;
        if c.reason == standby::Reason::Lost {
            self.st.must_remove = Some(old);
        }
        Ok(())
    }

    fn current_member(&self, id: MemberId) -> Result<&Member> {
        self.st
            .members
            .get(&id)
            .filter(|m| !m.removed)
            .ok_or(bad("not a current member"))
    }

    fn current_device(&self, id: DeviceId) -> Result<&Device> {
        self.st
            .devices
            .get(&id)
            .filter(|d| d.removed.is_none())
            .ok_or(SyncError::UnknownDevice)
    }

    fn steward_member(&self) -> MemberId {
        self.st.devices[&self.st.steward].member
    }

    /// `cutoffs` names exactly the member's current devices, in order, once each.
    fn check_cutoffs(&self, member: MemberId, cutoffs: &[Cutoff]) -> Result<()> {
        let want: Vec<DeviceId> = self
            .current_devices()
            .filter(|(_, d)| d.member == member)
            .map(|(id, _)| id)
            .collect();
        let got = cutoffs
            .iter()
            .map(|c| parse_device(&c.device))
            .collect::<Result<Vec<_>>>()?;
        if got != want {
            return Err(bad(
                "cutoffs name each of the member's current devices, in order",
            ));
        }
        Ok(())
    }

    pub fn space(&self) -> SpaceId {
        self.space
    }

    pub fn epoch(&self) -> u32 {
        self.st.epoch
    }

    /// How many times the steward role has moved; 0 for the first steward.
    pub fn term(&self) -> u64 {
        self.st.term
    }

    /// The steward device of the current term.
    pub fn steward(&self) -> DeviceId {
        self.st.steward
    }

    /// The steward device as of the entry at `pos`.
    pub fn steward_at_pos(&self, pos: u64) -> Option<DeviceId> {
        let entry = self.entries.get(usize::try_from(pos).ok()?)?;
        Some(self.steward_at(read_wire(&entry.bytes).ok()?.term)?.id())
    }

    /// The backup owner that stands at the head, with the hash of the `SetStandby` that named
    /// it (a claim's `standby_entry`): `None` if none was named, or the designation is void
    /// because its device or member was removed, its member is no longer an owner, or the
    /// steward changed since (A1.1). An urgent removal against the standby doesn't void it:
    /// an owner who objects refuses to co-sign the claim ([`super::standby::cosign`]).
    pub fn standby(&self) -> Option<(DeviceId, [u8; 32])> {
        let d = self.st.standby?;
        let device = self.current_device(d.device).ok()?;
        let owner = self
            .current_member(device.member)
            .is_ok_and(|m| m.role == Role::Owner);
        (owner && d.term == self.st.term).then(|| (d.device, self.hashes[d.pos as usize]))
    }

    /// The steward devices that dismissed the mark (or pending removal) whose request has
    /// this hash.
    pub fn dismissed_by(&self, request: &[u8; 32]) -> impl Iterator<Item = DeviceId> + '_ {
        self.st
            .dismissed
            .get(request)
            .into_iter()
            .flatten()
            .copied()
    }

    /// The steward identity of `term`, if the chain has reached it.
    pub fn steward_at(&self, term: u64) -> Option<PublicIdentity> {
        self.st.stewards.get(usize::try_from(term).ok()?).copied()
    }

    /// The hash of the last entry (a change's `head`).
    pub fn head(&self) -> [u8; 32] {
        self.hashes[self.hashes.len() - 1]
    }

    /// The position of the last entry (a change's `head_pos`).
    pub fn head_pos(&self) -> u64 {
        self.entries.len() as u64 - 1
    }

    /// The hash of the entry at `pos`, if the chain reaches it.
    pub fn hash_at(&self, pos: u64) -> Option<[u8; 32]> {
        self.hashes.get(usize::try_from(pos).ok()?).copied()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Whether an entry answers the request with this hash.
    pub fn answered(&self, request: &[u8; 32]) -> bool {
        self.st.answered.contains(request)
    }

    /// The nonce last applied for a request `kind` and `target` (`replaces`, §3).
    pub fn applied_nonce(&self, kind: &str, target: &str) -> Option<[u8; 16]> {
        self.st
            .applied
            .get(&(kind.to_owned(), target.to_owned()))
            .copied()
    }

    /// Whether an answer already applied this request nonce, from any signer.
    pub fn nonce_applied(&self, nonce: &[u8; 16]) -> bool {
        self.st.nonces.contains(nonce)
    }

    /// Whether a device with these keys may be added: its id and signing key are new to the
    /// space, removed devices included. [`Chain::append`] checks the same.
    pub fn check_new_device(&self, keys: &PublicIdentity) -> Result<()> {
        if self.st.devices.contains_key(&keys.id())
            || self
                .st
                .devices
                .values()
                .any(|d| d.keys.ed25519 == keys.ed25519)
        {
            return Err(SyncError::AlreadyPaired);
        }
        Ok(())
    }

    /// Whether a removal still waits for its `Rotate`, or for the new request mailbox after
    /// it: until then the chain takes no other entry, so the steward answers no other request.
    pub fn rekey_pending(&self) -> bool {
        self.st.must_rotate || self.st.must_renew_mailbox
    }

    /// The steward's request mailbox, once named.
    pub fn request_mailbox(&self) -> Option<&Mailbox> {
        self.st.request_mailbox.as_ref()
    }

    /// `member`'s role as of the entry at `pos`: `None` if it wasn't a member then (not yet
    /// added, or removed at or before `pos`).
    pub fn role_at(&self, member: MemberId, pos: u64) -> Option<Role> {
        self.st
            .roles
            .get(&member)?
            .iter()
            .take_while(|(at, _)| *at <= pos)
            .last()
            .and_then(|(_, role)| *role)
    }

    /// The cutoffs of `device`, in chain order.
    pub fn cutoffs(&self, device: DeviceId) -> &[CutoffAt] {
        self.st.cutoffs.get(&device).map_or(&[], Vec::as_slice)
    }

    /// The devices with a cutoff after position `pos`: whose changes a device that applied
    /// them under the chain up to `pos` judges again (§8).
    pub fn cut_after(&self, pos: u64) -> BTreeSet<DeviceId> {
        self.st
            .cutoffs
            .iter()
            .filter(|(_, cs)| cs.iter().any(|c| c.pos > pos))
            .map(|(d, _)| *d)
            .collect()
    }

    pub fn member(&self, id: MemberId) -> Option<&Member> {
        self.st.members.get(&id)
    }

    /// Any device ever added: a removed one's earlier changes still verify.
    pub fn device(&self, id: DeviceId) -> Option<&Device> {
        self.st.devices.get(&id)
    }

    /// The members now, not removed.
    pub fn current_members(&self) -> impl Iterator<Item = (MemberId, &Member)> {
        self.st
            .members
            .iter()
            .filter(|(_, m)| !m.removed)
            .map(|(id, m)| (*id, m))
    }

    /// The devices now, not removed, the steward included, in device id order.
    pub fn current_devices(&self) -> impl Iterator<Item = (DeviceId, &Device)> {
        self.st
            .devices
            .iter()
            .filter(|(_, d)| d.removed.is_none())
            .map(|(id, d)| (*id, d))
    }

    /// What the target device `to` signs to accept the steward role at the next entry.
    pub fn handover_accept_bytes(&self, to: DeviceId) -> Vec<u8> {
        accept_bytes(&self.space, self.st.term + 1, &self.head(), to)
    }

    /// This device's space key for `epoch`, from the entry that gave it to this device.
    pub fn key_for(&self, me: &DeviceKeys, epoch: u32) -> Result<GroupKey> {
        let mine = |w: &Wrapped| parse_device(&w.device).is_ok_and(|d| d == me.id());
        for entry in &self.entries {
            let wrapped = match read_wire(&entry.bytes)?.event {
                Event::Create(c) if epoch == 0 && mine(&c.key) => Some(c.key),
                Event::AddDevice(a) if a.epoch == epoch && mine(&a.key) => Some(a.key),
                Event::Rotate(r) if r.epoch == epoch => r.keys.into_iter().find(|w| mine(w)),
                _ => None,
            };
            if let Some(w) = wrapped {
                return unwrap(&self.space, epoch, &w, me);
            }
        }
        Err(bad("this device has no key for that epoch"))
    }
}

/// The space keys `entries` wrapped to `me`: what a device keeps from a voided branch until
/// everything sealed under them is sealed again under the winning branch's key (A1.4).
pub fn keys_in(space: &SpaceId, entries: &[Entry], me: &DeviceKeys) -> Result<Vec<GroupKey>> {
    let mine = |w: &Wrapped| parse_device(&w.device).is_ok_and(|d| d == me.id());
    let mut out = Vec::new();
    for entry in entries {
        let (epoch, w) = match read_wire(&entry.bytes)?.event {
            Event::AddDevice(a) if mine(&a.key) => (a.epoch, a.key),
            Event::Rotate(r) => match r.keys.into_iter().find(|w| mine(w)) {
                Some(w) => (r.epoch, w),
                None => continue,
            },
            _ => continue,
        };
        out.push(unwrap(space, epoch, &w, me)?);
    }
    Ok(out)
}

/// Signs `event` as the next entry of `chain`, with no checks: for tests of entries no
/// honest device writes.
#[cfg(test)]
pub(crate) fn sign_for_tests(
    by: &DeviceKeys,
    chain: &Chain,
    term: u64,
    signed_at: i64,
    event: Event,
) -> Entry {
    let n = chain.entries.len() as u64;
    sign(
        by,
        &chain.space,
        n,
        Some(chain.head()),
        term,
        signed_at,
        event,
    )
    .unwrap()
}

/// Whether the `Takeover` `t` beats the old-steward entry `e` at the same position, from
/// signed data only (A1.4); `before` is the chain both follow.
fn takeover_wins(before: &Chain, t: &Entry, e: &Entry, t_time: i64) -> Result<bool> {
    let tw = read_wire(&t.bytes)?;
    let ew = read_wire(&e.bytes)?;
    let Event::Takeover(tk) = &tw.event else {
        return Err(bad("not a takeover"));
    };
    let claim = b64::decode(&tk.claim.bytes).ok_or(bad("bad claim"))?;
    let lost = super::standby::read(&claim)?.reason == super::standby::Reason::Lost;
    // A third owner agreed with the claim. With reason `lost`, nothing the old key signs at
    // this place counts; with `offline`, only an entry against the standby does (A1.4).
    let cosigned = tk.cosign.is_some();
    if cosigned && lost {
        return Ok(true);
    }
    let standby = parse_device(&tk.new_steward)?;
    let member = before
        .device(standby)
        .ok_or(SyncError::UnknownDevice)?
        .member;
    let against = match &ew.event {
        Event::RemoveDevice(r) => parse_device(&r.device)? == standby,
        Event::RemoveMember(r) => parse_member(&r.member)? == member,
        Event::SetRole(s) => parse_member(&s.member)? == member && s.role != Role::Owner,
        // Clearing the designation or naming another device; naming the same standby again
        // doesn't stand against it.
        Event::SetStandby(d) => match &d.standby {
            None => true,
            Some(other) => parse_device(other)? != standby,
        },
        // A handover replaces the designation's term. With reason `lost` it's the lost key's.
        Event::Handover(_) => !lost,
        _ => false,
    };
    // With reason `lost`, `E.signed_at` is chosen by the key the claim calls lost; with a
    // co-signature, no device ranks by a time `E` declares about itself: only an entry
    // against the standby wins.
    Ok(!against && (lost || cosigned || ew.signed_at >= t_time.max(tw.signed_at)))
}

/// The steward's side: writes and signs entries. It holds the current space key and the
/// clock it stamps entries with.
pub struct StewardChain {
    chain: Chain,
    key: GroupKey,
    clock: Clock,
}

impl StewardChain {
    /// A new space whose steward is this device (`steward`, its space identity for the new
    /// space), with the creating owner as its first member, and epoch 0's key.
    pub fn create(
        steward: &DeviceKeys,
        space: SpaceId,
        kind: DeviceKind,
        mailbox: Mailbox,
        owner_name: &str,
        clock: Clock,
    ) -> Result<Self> {
        let key = GroupKey::generate(0)?;
        let event = Event::Create(Create {
            steward: b64::encode(&steward.public().to_bytes()),
            kind: kind_text(kind).to_owned(),
            mailbox,
            owner: MemberId::random()?.to_hex(),
            owner_name: owner_name.to_owned(),
            key: wrap(&space, &key, &steward.public())?,
        });
        let entry = sign(steward, &space, 0, None, 0, clock(), event)?;
        Ok(Self {
            chain: Chain::from_entries(&[entry], &steward.public())?,
            key,
            clock,
        })
    }

    /// The steward's side of a chain as loaded: `steward` must be its current steward, and
    /// the current space key is the one the chain gave it ([`Chain::key_for`]), so a stale
    /// or mismatched key can't be paired with the chain.
    pub fn from_parts(chain: Chain, steward: &DeviceKeys, clock: Clock) -> Result<Self> {
        if steward.id() != chain.steward() {
            return Err(bad("this device isn't the chain's steward"));
        }
        let key = chain.key_for(steward, chain.epoch())?;
        Ok(Self { chain, key, clock })
    }

    /// The standby takes over (A1.3): `me` is the standby that stands, the chain's head is
    /// still the claim's `based_on` (no stop reached it), and 24 hours have passed on this
    /// device's clock (`now_ms`, also the entry's `signed_at`) since the claim's `signed_at`.
    /// `mailbox` is the new request mailbox. With reason `lost`, the caller removes the old
    /// steward device next ([`StewardChain::remove_device`]), then names a new request
    /// mailbox; in either case it answers the waiting request first, then writes a
    /// checkpoint (§4.3).
    pub fn take_over(
        chain: Chain,
        me: &DeviceKeys,
        claim: &super::standby::SignedClaim,
        cosign: Option<&super::standby::SignedCosign>,
        mailbox: Mailbox,
        now_ms: i64,
        clock: Clock,
    ) -> Result<(Self, Entry)> {
        let c = super::standby::read(&claim.bytes)?;
        let Some((standby, entry)) = chain.standby() else {
            return Err(bad("no backup owner stands"));
        };
        if standby != me.id() || c.signer != me.id() {
            return Err(bad("this device isn't the backup owner"));
        }
        if c.based_on != (chain.head(), chain.head_pos()) {
            return Err(bad(
                "the chain moved since the claim: the claim was stopped",
            ));
        }
        if now_ms < c.signed_at.saturating_add(super::standby::WAIT_MS) {
            return Err(bad("24 hours haven't passed since the claim"));
        }
        let key = chain.key_for(me, chain.epoch())?;
        let event = Event::Takeover(Takeover {
            new_steward: me.id().to_hex(),
            old_steward: chain.steward().to_hex(),
            based_on: b64::encode(&chain.head()),
            standby_entry: b64::encode(&entry),
            claim: SignedMessage {
                bytes: b64::encode(&claim.bytes),
                signature: b64::encode(&claim.signature),
            },
            cosign: cosign.map(|c| SignedMessage {
                bytes: b64::encode(&c.bytes),
                signature: b64::encode(&c.signature),
            }),
            request_mailbox: mailbox,
        });
        let n = chain.entries.len() as u64;
        let entry = sign(
            me,
            &chain.space,
            n,
            Some(chain.head()),
            chain.st.term + 1,
            now_ms,
            event,
        )?;
        let mut chain = chain;
        chain.append_entry(entry.clone(), true)?;
        Ok((Self { chain, key, clock }, entry))
    }

    pub fn chain(&self) -> &Chain {
        &self.chain
    }

    pub fn key(&self) -> &GroupKey {
        &self.key
    }

    /// Signs the next entry as `steward` and appends it; the chain checks the signer.
    fn push(&mut self, steward: &DeviceKeys, event: Event) -> Result<Entry> {
        let c = &self.chain;
        let term = match event {
            Event::Handover(_) | Event::Takeover(_) => c.st.term + 1,
            _ => c.st.term,
        };
        let n = c.entries.len() as u64;
        let entry = sign(
            steward,
            &c.space,
            n,
            Some(c.head()),
            term,
            (self.clock)(),
            event,
        )?;
        self.chain.append(entry.clone())?;
        Ok(entry)
    }

    /// Adds a member; its devices follow with [`StewardChain::add_device`].
    pub fn add_member(
        &mut self,
        steward: &DeviceKeys,
        name: &str,
        role: Role,
        answers: Option<Answer>,
    ) -> Result<(MemberId, Entry)> {
        let member = MemberId::random()?;
        let entry = self.push(
            steward,
            Event::AddMember(AddMember {
                member: member.to_hex(),
                name: name.to_owned(),
                role,
                answers,
            }),
        )?;
        Ok((member, entry))
    }

    /// An invitation's answer: `AddMember` (which names the request) and the new member's
    /// first `AddDevice`, written together. If the second fails, the first is taken back, so a
    /// steward that saves after this call ([`super::save`] stores both in one transaction)
    /// never holds an answered invitation without its device.
    #[allow(clippy::too_many_arguments)]
    pub fn invite(
        &mut self,
        steward: &DeviceKeys,
        name: &str,
        role: Role,
        keys: &PublicIdentity,
        kind: DeviceKind,
        mailbox: Mailbox,
        answers: Option<Answer>,
    ) -> Result<(MemberId, [Entry; 2])> {
        let before = self.chain.clone();
        let (member, added) = self.add_member(steward, name, role, answers)?;
        match self.add_device(steward, keys, kind, member, mailbox, None) {
            Ok(device) => Ok((member, [added, device])),
            Err(e) => {
                self.chain = before;
                Err(e)
            }
        }
    }

    /// Adds a device of `member` with the current key.
    pub fn add_device(
        &mut self,
        steward: &DeviceKeys,
        keys: &PublicIdentity,
        kind: DeviceKind,
        member: MemberId,
        mailbox: Mailbox,
        answers: Option<Answer>,
    ) -> Result<Entry> {
        let key = wrap(&self.chain.space, &self.key, keys)?;
        self.push(
            steward,
            Event::AddDevice(AddDevice {
                keys: b64::encode(&keys.to_bytes()),
                kind: kind_text(kind).to_owned(),
                member: member.to_hex(),
                mailbox,
                epoch: self.key.epoch,
                key,
                answers,
            }),
        )
    }

    /// Changes a member's role; `cutoffs` gives, for each of its current devices, the last
    /// change judged under the old role.
    pub fn set_role(
        &mut self,
        steward: &DeviceKeys,
        member: MemberId,
        role: Role,
        cutoffs: &[(DeviceId, u64)],
        answers: Option<Answer>,
    ) -> Result<Entry> {
        self.push(
            steward,
            Event::SetRole(SetRole {
                member: member.to_hex(),
                role,
                cutoffs: cutoff_list(cutoffs),
                answers,
            }),
        )
    }

    /// Removes a device and rotates the key: two entries.
    pub fn remove_device(
        &mut self,
        steward: &DeviceKeys,
        device: DeviceId,
        requested_by: DeviceId,
        last_seq: u64,
        answers: Option<Answer>,
    ) -> Result<[Entry; 2]> {
        let before = self.chain.clone();
        let removed = self.push(
            steward,
            Event::RemoveDevice(RemoveDevice {
                device: device.to_hex(),
                requested_by: requested_by.to_hex(),
                last_seq,
                answers,
            }),
        )?;
        self.with_rotation(steward, before, removed)
    }

    /// Removes a member and every device of it, and rotates the key: two entries.
    pub fn remove_member(
        &mut self,
        steward: &DeviceKeys,
        member: MemberId,
        requested_by: DeviceId,
        cutoffs: &[(DeviceId, u64)],
        answers: Option<Answer>,
    ) -> Result<[Entry; 2]> {
        let before = self.chain.clone();
        let removed = self.push(
            steward,
            Event::RemoveMember(RemoveMember {
                member: member.to_hex(),
                requested_by: requested_by.to_hex(),
                cutoffs: cutoff_list(cutoffs),
                answers,
            }),
        )?;
        self.with_rotation(steward, before, removed)
    }

    /// Puts back a chain and key taken before a step that failed halfway.
    pub(crate) fn restore(&mut self, chain: Chain, key: GroupKey) {
        self.chain = chain;
        self.key = key;
    }

    /// The `Rotate` that follows a removal. The two go together: if the rotation can't be
    /// written, the removal is taken back out of the chain too, so the steward is never left
    /// holding a removal nobody received.
    fn with_rotation(
        &mut self,
        steward: &DeviceKeys,
        before: Chain,
        removed: Entry,
    ) -> Result<[Entry; 2]> {
        match self.rotate(steward, None) {
            Ok(rotated) => Ok([removed, rotated]),
            Err(e) => {
                self.chain = before;
                Err(e)
            }
        }
    }

    /// A new space key, wrapped to the current devices.
    pub fn rotate(&mut self, steward: &DeviceKeys, answers: Option<Answer>) -> Result<Entry> {
        let epoch = self.key.epoch.checked_add(1).ok_or(bad("no epochs left"))?;
        let next = GroupKey::generate(epoch)?;
        let keys = self
            .chain
            .current_devices()
            .map(|(_, d)| wrap(&self.chain.space, &next, &d.keys))
            .collect::<Result<Vec<_>>>()?;
        let entry = self.push(
            steward,
            Event::Rotate(Rotate {
                epoch: next.epoch,
                keys,
                answers,
            }),
        )?;
        self.key = next;
        Ok(entry)
    }

    /// Dismisses urgent removal marks, named by their requests' hashes (A2.3).
    pub fn dismiss_removal(
        &mut self,
        steward: &DeviceKeys,
        marks: &[[u8; 32]],
        reason: &str,
    ) -> Result<Entry> {
        self.push(
            steward,
            Event::DismissRemoval(DismissRemoval {
                targets: marks.iter().map(|h| b64::encode(h)).collect(),
                reason: reason.to_owned(),
            }),
        )
    }

    /// Names the backup owner (`Some((device, statement))`), or clears it (A1.1).
    pub fn set_standby(
        &mut self,
        steward: &DeviceKeys,
        standby: Option<(DeviceId, SignedMessage)>,
        answers: Option<Answer>,
    ) -> Result<Entry> {
        let (standby, statement) = match standby {
            Some((d, s)) => (Some(d.to_hex()), Some(s)),
            None => (None, None),
        };
        self.push(
            steward,
            Event::SetStandby(SetStandby {
                standby,
                statement,
                answers,
            }),
        )
    }

    /// Stops a takeover claim (its hash) when the steward has nothing else to write (A1.2).
    pub fn standby_stop(&mut self, steward: &DeviceKeys, claim: &[u8; 32]) -> Result<Entry> {
        self.push(
            steward,
            Event::StandbyStop(StandbyStop {
                claim: b64::encode(claim),
            }),
        )
    }

    /// Names the steward's request mailbox (§3); after a removal, a new one.
    pub fn set_request_mailbox(&mut self, steward: &DeviceKeys, mailbox: Mailbox) -> Result<Entry> {
        self.push(steward, Event::SetRequestMailbox(mailbox))
    }

    /// A checkpoint: `digest` of the space's records at `vector`.
    pub fn checkpoint(
        &mut self,
        steward: &DeviceKeys,
        vector: &Vector,
        digest: &[u8; 32],
    ) -> Result<Entry> {
        self.push(
            steward,
            Event::Checkpoint(Checkpoint {
                vector: vector
                    .0
                    .iter()
                    .map(|(d, seq)| VectorEntry {
                        device: d.to_hex(),
                        seq: *seq,
                    })
                    .collect(),
                digest: b64::encode(digest),
            }),
        )
    }

    /// Hands the steward role to `to`, which signed [`Chain::handover_accept_bytes`]. This
    /// device is no longer the steward after it, so the chain is given back.
    pub fn handover(
        mut self,
        steward: &DeviceKeys,
        to: DeviceId,
        accepted: &[u8; 64],
    ) -> Result<(Chain, Entry)> {
        let based_on = b64::encode(&self.chain.head());
        let entry = self.push(
            steward,
            Event::Handover(Handover {
                to: to.to_hex(),
                based_on,
                accepted: b64::encode(accepted),
            }),
        )?;
        Ok((self.chain, entry))
    }
}

fn cutoff_list(cutoffs: &[(DeviceId, u64)]) -> Vec<Cutoff> {
    let mut sorted = cutoffs.to_vec();
    sorted.sort_by_key(|(d, _)| *d);
    sorted
        .into_iter()
        .map(|(d, last_seq)| Cutoff {
            device: d.to_hex(),
            last_seq,
        })
        .collect()
}

fn sign(
    steward: &DeviceKeys,
    space: &SpaceId,
    n: u64,
    prev: Option<[u8; 32]>,
    term: u64,
    signed_at: i64,
    event: Event,
) -> Result<Entry> {
    let mut bytes = ENTRY_PREFIX.to_vec();
    serde_json::to_writer(
        &mut bytes,
        &EntryWire {
            v: CHAIN_VERSION,
            space: b64::encode(&space.0),
            n,
            prev: prev.map(|h| b64::encode(&h)).unwrap_or_default(),
            term,
            signed_at,
            event,
        },
    )
    .map_err(|_| bad("encode space entry"))?;
    Ok(Entry {
        signature: steward.sign(&bytes),
        bytes,
    })
}

#[cfg(test)]
mod tests;
