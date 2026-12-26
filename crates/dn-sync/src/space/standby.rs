//! The backup owner's claim (ADR-0035 Amendment A1.2): how a standby that the steward named
//! ([`Chain::standby`]) says it will take over, and how every device checks that claim and
//! records when it first saw it.
//!
//! - **A waiting change reaches the standby.** A device whose request has had no answer for
//!   1 hour also delivers it, unchanged, to the standby ([`copy_to`]).
//! - **The claim** is a signed message: `dn-space-takeover-claim v1`, a newline and one
//!   canonical JSON object with `space`, `signer`, `signed_at`, `nonce`, `standby_entry`,
//!   `based_on` (hash and position), `old_steward`, `waiting` (the request itself) and
//!   `reason` (`offline` or `lost`). The standby signs it with [`claim`] and sends it in an
//!   ordinary space envelope to every member device and to the steward's request mailbox.
//! - **Another owner co-signs it** ([`cosign`]) when the chain holds a third owner: an owner
//!   member that is neither the steward's member nor the standby's ([`needs_cosign`]). The
//!   co-signature, `dn-space-takeover-cosign v1`, names the space, term, `based_on`, the
//!   standby and the claim's hash, and travels beside the claim. **Not co-signing is how an
//!   owner objects:** a co-signature is signed data, so every device decides alike. In a
//!   space with no third owner none is needed, and none is accepted.
//! - **Every device checks it at first sight** ([`check`]) and records the time it first saw
//!   it on its own clock ([`see`]): the takeover's 24-hour wait counts from there, on each
//!   device, whatever the claim's `signed_at` says.
//! - **The steward stops it** with any entry at `based_on` + 1 ([`stopped`]), such as
//!   `StandbyStop` when it has nothing else to write.
//!
//! Nothing here trusts a clock but this device's own: `signed_at` only bounds how old a claim
//! may be, and shows when a claim was dated before it arrived ([`dated_back_hours`]).

use super::chain::SignedMessage;
use super::request::{self, Ask, SignedRequest};
use super::{Chain, Mailbox};
use crate::b64;
use crate::identity::{DeviceId, DeviceKeys};
use crate::signed::lower_hex;
use crate::{Result, SyncError};
use aws_lc_rs::digest::{SHA256, digest};
use dn_plugin_api::canonical_json;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

const CLAIM_PREFIX: &[u8] = b"dn-space-takeover-claim v1\n";
/// The most a claim's bytes may be: it carries one request.
const MAX_CLAIM: usize = 24 * 1024;
const MINUTE_MS: i64 = 60 * 1000;
const HOUR_MS: i64 = 60 * MINUTE_MS;
/// How long a request goes unanswered before it is also sent to the standby.
pub const COPY_AFTER_MS: i64 = HOUR_MS;
/// How long every device waits, on its own clock from first sight, before it follows.
pub const WAIT_MS: i64 = 24 * HOUR_MS;
/// How far ahead of this device's clock a claim may be signed.
pub const AHEAD_MS: i64 = 5 * MINUTE_MS;
/// A claim not taken up within this long of its `signed_at` expires.
pub const MAX_AGE_MS: i64 = 7 * 24 * HOUR_MS;

/// Why the backup owner takes over (A1.3): what happens to the old steward device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// It stays a member: an owner's device that was offline.
    Offline,
    /// It is removed and the key rotated right after the takeover.
    Lost,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BasedOnWire {
    hash: String,
    pos: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimWire {
    space: String,
    signer: String,
    signed_at: i64,
    nonce: String,
    standby_entry: String,
    based_on: BasedOnWire,
    old_steward: String,
    waiting: SignedMessage,
    reason: Reason,
}

/// A claim's signed bytes and signature, as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedClaim {
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

impl SignedClaim {
    /// SHA-256 of the bytes and the signature: what `StandbyStop` and `Takeover` name.
    pub fn hash(&self) -> [u8; 32] {
        let mut input = self.bytes.clone();
        input.extend_from_slice(&self.signature);
        let mut h = [0u8; 32];
        h.copy_from_slice(digest(&SHA256, &input).as_ref());
        h
    }
}

/// A claim as read from its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub space: super::SpaceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    /// The hash of the `SetStandby` that names the signer.
    pub standby_entry: [u8; 32],
    /// The claimant's chain head: its hash and position.
    pub based_on: ([u8; 32], u64),
    pub old_steward: DeviceId,
    pub waiting: SignedRequest,
    pub reason: Reason,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Reads a claim's bytes: the size, the label, one object in canonical form. The signature
/// isn't checked here.
pub fn read(bytes: &[u8]) -> Result<Claim> {
    let bad = |what| SyncError::Protocol(what);
    if bytes.len() > MAX_CLAIM {
        return Err(bad("a takeover claim that is too large"));
    }
    let body = bytes
        .strip_prefix(CLAIM_PREFIX)
        .ok_or(bad("not a takeover claim"))?;
    let value: Value = serde_json::from_slice(body).map_err(|_| bad("unreadable claim"))?;
    if canonical_json(&value).ok().as_deref() != Some(body) {
        return Err(bad("a claim not in canonical JSON"));
    }
    let w: ClaimWire = serde_json::from_value(value).map_err(|_| bad("unreadable claim"))?;
    let id = |text: &str, what| lower_hex(text, what).map_err(|_| bad("bad id in a claim"));
    Ok(Claim {
        space: crate::change::GroupId(
            b64::decode_array::<16>(&w.space).ok_or(bad("bad space in a claim"))?,
        ),
        signer: DeviceId(id(&w.signer, "signer")?),
        signed_at: w.signed_at,
        nonce: id(&w.nonce, "nonce")?,
        standby_entry: b64::decode_array::<32>(&w.standby_entry).ok_or(bad("bad hash"))?,
        based_on: (
            b64::decode_array::<32>(&w.based_on.hash).ok_or(bad("bad hash"))?,
            w.based_on.pos,
        ),
        old_steward: DeviceId(id(&w.old_steward, "old_steward")?),
        waiting: SignedRequest {
            bytes: b64::decode(&w.waiting.bytes).ok_or(bad("bad waiting request"))?,
            signature: b64::decode_array::<64>(&w.waiting.signature)
                .ok_or(bad("bad waiting request"))?,
        },
        reason: w.reason,
    })
}

/// A claim [`check`] accepted, with its signed bytes: what [`see`] records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckedClaim {
    signed: SignedClaim,
    cosign: Option<SignedCosign>,
    claim: Claim,
}

impl CheckedClaim {
    pub fn signed(&self) -> &SignedClaim {
        &self.signed
    }

    /// Its co-signature, where the chain needs one.
    pub fn cosign(&self) -> Option<&SignedCosign> {
        self.cosign.as_ref()
    }
}

impl std::ops::Deref for CheckedClaim {
    type Target = Claim;
    fn deref(&self) -> &Claim {
        &self.claim
    }
}

/// Why a device refuses a claim (A1.2 step 4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Malformed(&'static str),
    /// The signer isn't the standby `standby_entry` names, or the designation is void at
    /// this device's head.
    NotTheStandby,
    /// The co-signature is missing, not needed, or doesn't hold: says why.
    Cosign(&'static str),
    /// The waiting request isn't one the standby may claim on: says why.
    Waiting(&'static str),
    /// Signed more than 5 minutes ahead of this device's clock.
    FromTheFuture,
    /// Signed more than 7 days ago.
    Expired,
    /// This device holds steward entries after `based_on`: the claim is stopped, and the
    /// device sends the standby the entries from this position on.
    Superseded {
        send_from: u64,
    },
    /// `based_on` is past this device's head: it fetches the chain, then checks again.
    Behind,
    /// `based_on` isn't an entry of this device's chain.
    OtherBranch,
}

/// Checks a claim and its co-signature against the chain at this device's head and its
/// clock `now_ms`. Only the standby that stands at this device's head gets an answer about
/// the chain (`Superseded`, `Behind`, `OtherBranch`): anyone else is `NotTheStandby`, and is
/// sent nothing. The co-signature is checked last ([`check_cosign`]).
pub fn check(
    chain: &Chain,
    signed: &SignedClaim,
    cosign: Option<&SignedCosign>,
    now_ms: i64,
) -> Result<std::result::Result<CheckedClaim, Refused>> {
    check_at(chain, signed, cosign, now_ms, false)
}

/// [`check`], for the claim of a `Takeover` the chain has accepted, on a device whose head
/// is still the claim's `based_on` (`at_head`): in a space that needs a co-signature, a
/// claim more than 7 days old is still taken, up to [`MAX_LATE_MS`] after the
/// co-signature. The chain holds the `Takeover` to within 7 days of the claim and 24 hours
/// after the co-signature, and the co-signer refused a back-dated claim, so a device that
/// was offline that whole time catches up, after its own 24 hours. It voids nothing: it
/// holds no entry after `based_on`. A device that does, or a space with no co-signature,
/// judges the claim's age by its own clock, and an expired claim stays refused.
pub fn check_with_takeover(
    chain: &Chain,
    signed: &SignedClaim,
    cosign: Option<&SignedCosign>,
    now_ms: i64,
    at_head: bool,
) -> Result<std::result::Result<CheckedClaim, Refused>> {
    // A co-signature where none is needed is refused below ([`check_cosign`]). The cap counts
    // from the co-signature, but no later than 5 minutes after the claim: an honest co-signer
    // signs no later, so a colluding one can't stretch it.
    let late_ok = at_head
        && match cosign {
            Some(m) => match (read_cosign(&m.bytes), read(&signed.bytes)) {
                (Ok(co), Ok(claim)) => {
                    let from = co.signed_at.min(claim.signed_at.saturating_add(AHEAD_MS));
                    now_ms <= from.saturating_add(MAX_LATE_MS)
                }
                (Err(SyncError::Protocol(why)), _) => return Ok(Err(Refused::Cosign(why))),
                (_, Err(SyncError::Protocol(why))) => return Ok(Err(Refused::Malformed(why))),
                (Err(e), _) | (_, Err(e)) => return Err(e),
            },
            None => false,
        };
    check_at(chain, signed, cosign, now_ms, late_ok)
}

/// How long after its co-signature, or 5 minutes after the claim if that is earlier, a device
/// still at a claim's `based_on` first sees a co-signed claim and follows its `Takeover`
/// ([`check_with_takeover`]): 30 days. Past that,
/// a claim held back that long doesn't take over a device that was dormant for months.
pub const MAX_LATE_MS: i64 = 30 * 24 * HOUR_MS;

fn check_at(
    chain: &Chain,
    signed: &SignedClaim,
    cosign: Option<&SignedCosign>,
    now_ms: i64,
    late_ok: bool,
) -> Result<std::result::Result<CheckedClaim, Refused>> {
    let claim = match check_claim(chain, signed, now_ms, late_ok)? {
        Ok(c) => c,
        Err(why) => return Ok(Err(why)),
    };
    if let Err(why) = check_cosign(chain, signed, &claim, cosign, now_ms) {
        return Ok(Err(why));
    }
    Ok(Ok(CheckedClaim {
        signed: signed.clone(),
        cosign: cosign.cloned(),
        claim,
    }))
}

/// Every check of [`check`] but the co-signature's: what the standby runs before it asks
/// for one, and a co-signer before it gives one.
fn check_claim(
    chain: &Chain,
    signed: &SignedClaim,
    now_ms: i64,
    late_ok: bool,
) -> Result<std::result::Result<Claim, Refused>> {
    let c = match read(&signed.bytes) {
        Ok(c) => c,
        Err(SyncError::Protocol(why)) => return Ok(Err(Refused::Malformed(why))),
        Err(e) => return Err(e),
    };
    if c.space != chain.space() {
        return Ok(Err(Refused::Malformed("a claim of another space")));
    }
    let Some(signer) = chain.device(c.signer).filter(|d| d.removed.is_none()) else {
        return Ok(Err(Refused::NotTheStandby));
    };
    if signer
        .keys
        .verify_strict(&signed.bytes, &signed.signature)
        .is_err()
    {
        return Ok(Err(Refused::Malformed(
            "a claim's signature doesn't verify",
        )));
    }
    if c.signed_at > now_ms.saturating_add(AHEAD_MS) {
        return Ok(Err(Refused::FromTheFuture));
    }
    if !late_ok && now_ms > c.signed_at.saturating_add(MAX_AGE_MS) {
        return Ok(Err(Refused::Expired));
    }
    if chain.standby() != Some((c.signer, c.standby_entry)) {
        return Ok(Err(Refused::NotTheStandby));
    }
    let (hash, pos) = c.based_on;
    match chain.hash_at(pos) {
        // A claim on a chain this device doesn't hold yet: it fetches the chain and checks
        // again. Its first sight is recorded only then, so the wait can only be longer.
        None => return Ok(Err(Refused::Behind)),
        Some(h) if h != hash => return Ok(Err(Refused::OtherBranch)),
        Some(_) if pos < chain.head_pos() => {
            return Ok(Err(Refused::Superseded { send_from: pos + 1 }));
        }
        Some(_) => {}
    }
    if c.old_steward != chain.steward() {
        return Ok(Err(Refused::Malformed("a claim names another old steward")));
    }
    if let Err(why) = waiting_ok(chain, &c.waiting, c.signed_at) {
        return Ok(Err(Refused::Waiting(why)));
    }
    Ok(Ok(c))
}

/// The waiting request is validly signed by a current device, unexpired at `at`, not
/// answered in the chain, and of a kind its signer may request.
pub(crate) fn waiting_ok(
    chain: &Chain,
    waiting: &SignedRequest,
    at: i64,
) -> std::result::Result<(), &'static str> {
    let r = request::read(&waiting.bytes).map_err(|_| "a malformed request")?;
    let device = chain
        .device(r.signer)
        .filter(|d| d.removed.is_none())
        .ok_or("a request from no current device")?;
    device
        .keys
        .verify_strict(&waiting.bytes, &waiting.signature)
        .map_err(|_| "a request whose signature doesn't verify")?;
    let lifetime = r.expires_at.checked_sub(r.signed_at);
    if r.space != chain.space()
        || lifetime.is_none_or(|l| l <= 0 || l > request::MAX_LIFETIME_MS)
        || at < r.signed_at
        || at > r.expires_at
    {
        return Err("a request not valid when the claim was signed");
    }
    if chain.answered(&waiting.hash()) {
        return Err("a request already answered");
    }
    if let Some((kind, target)) = r.ask.scope()
        && chain.applied_nonce(kind, &target) != r.replaces
    {
        return Err("a request superseded by a later one");
    }
    request::allowed(chain, device.member, &r.ask)
        .map_err(|_| "a request its signer may not make")?;
    if matches!(r.ask, Ask::SetStandby { .. }) {
        // Naming the backup owner is the steward's own; it can't start a takeover.
        return Err("a request only the steward's member makes");
    }
    Ok(())
}

/// The standby's claim, signed as `me`, over the waiting request it holds. It runs the checks
/// every device will run but the co-signature's, so it doesn't send a claim they would
/// refuse. Where the chain needs one ([`needs_cosign`]), the standby then asks a third
/// owner's device for it ([`cosign`]).
pub fn claim(
    me: &DeviceKeys,
    chain: &Chain,
    waiting: &SignedRequest,
    reason: Reason,
    now_ms: i64,
) -> Result<std::result::Result<SignedClaim, Refused>> {
    let Some((standby, entry)) = chain.standby() else {
        return Ok(Err(Refused::NotTheStandby));
    };
    if standby != me.id() {
        return Ok(Err(Refused::NotTheStandby));
    }
    let mut nonce = [0u8; 16];
    aws_lc_rs::rand::fill(&mut nonce).map_err(|_| SyncError::Crypto("random"))?;
    let w = ClaimWire {
        space: b64::encode(&chain.space().0),
        signer: me.id().to_hex(),
        signed_at: now_ms,
        nonce: hex(&nonce),
        standby_entry: b64::encode(&entry),
        based_on: BasedOnWire {
            hash: b64::encode(&chain.head()),
            pos: chain.head_pos(),
        },
        old_steward: chain.steward().to_hex(),
        waiting: SignedMessage {
            bytes: b64::encode(&waiting.bytes),
            signature: b64::encode(&waiting.signature),
        },
        reason,
    };
    let value = serde_json::to_value(&w).map_err(|_| SyncError::Protocol("encode claim"))?;
    let mut bytes = CLAIM_PREFIX.to_vec();
    bytes.extend(canonical_json(&value).map_err(|_| SyncError::Protocol("encode claim"))?);
    let signed = SignedClaim {
        signature: me.sign(&bytes),
        bytes,
    };
    Ok(check_claim(chain, &signed, now_ms, false)?.map(|_| signed))
}

const COSIGN_PREFIX: &[u8] = b"dn-space-takeover-cosign v1\n";
/// The most a co-signature's bytes may be.
const MAX_COSIGN: usize = 2 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CosignWire {
    space: String,
    signer: String,
    signed_at: i64,
    nonce: String,
    term: u64,
    based_on: BasedOnWire,
    standby: String,
    claim: String,
}

/// A co-signature's signed bytes and signature, as it travels beside its claim and in the
/// `Takeover`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedCosign {
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

/// A co-signature as read from its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cosign {
    pub space: super::SpaceId,
    /// The co-signing device.
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    pub term: u64,
    pub based_on: ([u8; 32], u64),
    pub standby: DeviceId,
    /// The hash of the signed claim ([`SignedClaim::hash`]).
    pub claim: [u8; 32],
}

/// Reads a co-signature's bytes: the size, the label, one object in canonical form. The
/// signature isn't checked here.
pub fn read_cosign(bytes: &[u8]) -> Result<Cosign> {
    let bad = |what| SyncError::Protocol(what);
    if bytes.len() > MAX_COSIGN {
        return Err(bad("a co-signature that is too large"));
    }
    let body = bytes
        .strip_prefix(COSIGN_PREFIX)
        .ok_or(bad("not a co-signature"))?;
    let value: Value = serde_json::from_slice(body).map_err(|_| bad("unreadable co-signature"))?;
    if canonical_json(&value).ok().as_deref() != Some(body) {
        return Err(bad("a co-signature not in canonical JSON"));
    }
    let w: CosignWire =
        serde_json::from_value(value).map_err(|_| bad("unreadable co-signature"))?;
    let id = |text: &str, what| lower_hex(text, what).map_err(|_| bad("bad id in a co-signature"));
    Ok(Cosign {
        space: crate::change::GroupId(
            b64::decode_array::<16>(&w.space).ok_or(bad("bad space in a co-signature"))?,
        ),
        signer: DeviceId(id(&w.signer, "signer")?),
        signed_at: w.signed_at,
        nonce: id(&w.nonce, "nonce")?,
        term: w.term,
        based_on: (
            b64::decode_array::<32>(&w.based_on.hash).ok_or(bad("bad hash"))?,
            w.based_on.pos,
        ),
        standby: DeviceId(id(&w.standby, "standby")?),
        claim: b64::decode_array::<32>(&w.claim).ok_or(bad("bad hash"))?,
    })
}

/// The owner members who may co-sign a claim on this chain (A1.2 step 3): current owners
/// other than the steward's member and the standby's. Empty when the chain names no standby.
fn cosigners(chain: &Chain) -> BTreeSet<super::MemberId> {
    let member_of = |d: DeviceId| chain.device(d).map(|x| x.member);
    let Some(standby) = chain.standby().and_then(|(d, _)| member_of(d)) else {
        return BTreeSet::new();
    };
    let steward = member_of(chain.steward());
    chain
        .current_devices()
        .map(|(_, d)| d.member)
        .filter(|m| Some(*m) != steward && *m != standby)
        .filter(|m| {
            chain
                .member(*m)
                .is_some_and(|x| !x.removed && x.role == super::Role::Owner)
        })
        .collect()
}

/// Whether a claim on this chain needs a co-signature: it holds a third owner, with a current
/// device, beside the steward's member and the standby's. A fact of the chain, so every
/// device decides alike.
pub fn needs_cosign(chain: &Chain) -> bool {
    !cosigners(chain).is_empty()
}

/// A third owner's device `me` co-signs `claim`, after the checks every device runs on the
/// claim itself and these: the chain needs a co-signature, `me` is a current device of an
/// owner who may give one, and the claim is dated no earlier than 5 minutes before this
/// device's clock and no later than it, so a co-signature never vouches for a back-dated
/// claim. The co-signature is dated now: the takeover is signed no earlier than 24 hours
/// after it, which every device checks from signed data alone. Its person has
/// seen the claim, its reason and the waiting change, and chose to co-sign; not co-signing is
/// how an owner objects.
pub fn cosign(
    me: &DeviceKeys,
    chain: &Chain,
    signed: &SignedClaim,
    now_ms: i64,
) -> Result<std::result::Result<SignedCosign, Refused>> {
    let claim = match check_claim(chain, signed, now_ms, false)? {
        Ok(c) => c,
        Err(why) => return Ok(Err(why)),
    };
    let mine = chain.device(me.id()).filter(|d| d.removed.is_none());
    if !mine.is_some_and(|d| cosigners(chain).contains(&d.member)) {
        return Ok(Err(Refused::Cosign("only a third owner's device co-signs")));
    }
    if claim.signed_at < now_ms.saturating_sub(AHEAD_MS) {
        return Ok(Err(Refused::Cosign(
            "a claim dated before it reached this device",
        )));
    }
    // The co-signature is dated now, and the takeover can't come before it plus 24 hours.
    if claim.signed_at > now_ms {
        return Ok(Err(Refused::Cosign(
            "a claim dated after this device's clock",
        )));
    }
    let mut nonce = [0u8; 16];
    aws_lc_rs::rand::fill(&mut nonce).map_err(|_| SyncError::Crypto("random"))?;
    let w = CosignWire {
        space: b64::encode(&chain.space().0),
        signer: me.id().to_hex(),
        signed_at: now_ms,
        nonce: hex(&nonce),
        term: chain.term(),
        based_on: BasedOnWire {
            hash: b64::encode(&claim.based_on.0),
            pos: claim.based_on.1,
        },
        standby: claim.signer.to_hex(),
        claim: b64::encode(&signed.hash()),
    };
    let value = serde_json::to_value(&w).map_err(|_| SyncError::Protocol("encode co-signature"))?;
    let mut bytes = COSIGN_PREFIX.to_vec();
    bytes.extend(canonical_json(&value).map_err(|_| SyncError::Protocol("encode co-signature"))?);
    Ok(Ok(SignedCosign {
        signature: me.sign(&bytes),
        bytes,
    }))
}

/// The co-signature check (A1.2 step 4), on the chain at the claim's `based_on`: where the
/// chain needs one, it is signed by a current device of a third owner, names this space, the
/// chain's term, the claim's `based_on`, its signer as the standby and its hash, and is
/// signed no earlier than the claim and no later than 5 minutes ahead of this device's clock
/// (`now_ms`; `None` for a check that doesn't look at the clock). Where the chain needs none,
/// none is accepted.
pub(crate) fn check_cosign(
    chain: &Chain,
    signed: &SignedClaim,
    claim: &Claim,
    cosign: Option<&SignedCosign>,
    now_ms: impl Into<Option<i64>>,
) -> std::result::Result<(), Refused> {
    let allowed = cosigners(chain);
    let Some(cs) = cosign else {
        return match allowed.is_empty() {
            true => Ok(()),
            false => Err(Refused::Cosign("a claim another owner hasn't co-signed")),
        };
    };
    if allowed.is_empty() {
        return Err(Refused::Cosign(
            "a co-signature in a space with no third owner",
        ));
    }
    let c = read_cosign(&cs.bytes).map_err(|_| Refused::Cosign("a malformed co-signature"))?;
    let device = chain
        .device(c.signer)
        .filter(|d| d.removed.is_none() && allowed.contains(&d.member))
        .ok_or(Refused::Cosign("a co-signature by no third owner's device"))?;
    device
        .keys
        .verify_strict(&cs.bytes, &cs.signature)
        .map_err(|_| Refused::Cosign("a co-signature whose signature doesn't verify"))?;
    if c.space != chain.space()
        || c.term != chain.term()
        || c.based_on != claim.based_on
        || c.standby != claim.signer
        || c.claim != signed.hash()
    {
        return Err(Refused::Cosign("a co-signature for another claim"));
    }
    if c.signed_at < claim.signed_at
        || now_ms
            .into()
            .is_some_and(|now| c.signed_at > now.saturating_add(AHEAD_MS))
    {
        return Err(Refused::Cosign("a co-signature dated out of bounds"));
    }
    Ok(())
}

/// Whether the chain has stopped the claim: it holds an entry at `based_on` + 1. Part of the
/// takeover's checks; a device that holds one refuses the claim as superseded.
pub fn stopped(chain: &Chain, claim: &Claim) -> bool {
    chain.head_pos() > claim.based_on.1
}

/// Where a device also sends a request unanswered since `asked_at`: the standby's sync
/// mailbox, once an hour has passed and the chain names a standby.
pub fn copy_to(chain: &Chain, asked_at: i64, now_ms: i64) -> Option<(DeviceId, Mailbox)> {
    if now_ms.saturating_sub(asked_at) < COPY_AFTER_MS {
        return None;
    }
    let (standby, _) = chain.standby()?;
    Some((standby, chain.device(standby)?.mailbox.clone()))
}

/// `claim` with its fields edited by `edit`, signed again by `by`: for tests of claims no
/// honest standby makes.
#[cfg(test)]
pub(crate) fn resign(
    by: &DeviceKeys,
    claim: &SignedClaim,
    edit: impl FnOnce(&mut serde_json::Value),
) -> SignedClaim {
    let json = claim.bytes.strip_prefix(CLAIM_PREFIX).unwrap();
    let mut v: serde_json::Value = serde_json::from_slice(json).unwrap();
    edit(&mut v);
    let mut bytes = CLAIM_PREFIX.to_vec();
    bytes.extend(canonical_json(&v).unwrap());
    SignedClaim {
        signature: by.sign(&bytes),
        bytes,
    }
}

/// `by`'s co-signature of `claim` for `term`, signed at `at`, made with no checks: for tests
/// of co-signatures no honest device makes, and of the chain's own check.
#[cfg(test)]
pub(crate) fn cosign_for_tests(
    by: &DeviceKeys,
    claim: &SignedClaim,
    term: u64,
    at: i64,
) -> SignedCosign {
    let c = read(&claim.bytes).unwrap();
    let w = CosignWire {
        space: b64::encode(&c.space.0),
        signer: by.id().to_hex(),
        signed_at: at,
        nonce: "00".repeat(16),
        term,
        based_on: BasedOnWire {
            hash: b64::encode(&c.based_on.0),
            pos: c.based_on.1,
        },
        standby: c.signer.to_hex(),
        claim: b64::encode(&claim.hash()),
    };
    let mut bytes = COSIGN_PREFIX.to_vec();
    bytes.extend(canonical_json(&serde_json::to_value(&w).unwrap()).unwrap());
    SignedCosign {
        signature: by.sign(&bytes),
        bytes,
    }
}

pub(crate) const MIGRATION: &str = "
-- Takeover claims this device checked (ADR-0035 Amendment A1.2), with when it first saw each
-- on its own clock: a device follows a takeover only 24 hours after that.
-- One claim per standby and term: a later claim by the same standby in the same term
-- replaces the earlier one, and its wait starts again.
CREATE TABLE sync_space_claims (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    claim      BLOB    NOT NULL CHECK (length(claim) = 32),
    signer     BLOB    NOT NULL CHECK (length(signer) = 16),
    term       INTEGER NOT NULL,
    signed_at  INTEGER NOT NULL,
    first_seen INTEGER NOT NULL,
    bytes      BLOB    NOT NULL,
    signature  BLOB    NOT NULL CHECK (length(signature) = 64),
    PRIMARY KEY (space, claim),
    UNIQUE (space, signer, term)
) WITHOUT ROWID;
";

/// Records a claim [`check`] accepted, first seen at `now_ms`. Seeing it again changes
/// nothing. A device keeps one claim per standby and term: another claim by the same standby
/// in the same term replaces it, first seen now, so sending a new claim only makes the
/// standby's own wait longer. Returns when this device first saw it.
pub fn see(
    conn: &rusqlite::Connection,
    chain: &Chain,
    checked: &CheckedClaim,
    now_ms: i64,
) -> Result<i64> {
    let space = chain.space();
    let (signed, claim) = (&checked.signed, &checked.claim);
    let term = i64::try_from(chain.term()).map_err(|_| SyncError::Protocol("bad term"))?;
    conn.execute(
        "DELETE FROM sync_space_claims
         WHERE space = ?1 AND signer = ?2 AND term = ?3 AND claim <> ?4",
        rusqlite::params![
            space.0.as_slice(),
            claim.signer.0.as_slice(),
            term,
            signed.hash().as_slice()
        ],
    )?;
    conn.execute(
        "INSERT INTO sync_space_claims
         (space, claim, signer, term, signed_at, first_seen, bytes, signature)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
        rusqlite::params![
            space.0.as_slice(),
            signed.hash().as_slice(),
            claim.signer.0.as_slice(),
            term,
            claim.signed_at,
            now_ms,
            signed.bytes,
            signed.signature.as_slice()
        ],
    )?;
    first_seen(conn, &space, &signed.hash())?.ok_or(SyncError::Protocol("a claim not kept"))
}

/// When this device first saw the claim with this hash, if it did.
pub fn first_seen(
    conn: &rusqlite::Connection,
    space: &super::SpaceId,
    claim: &[u8; 32],
) -> Result<Option<i64>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .query_row(
            "SELECT first_seen FROM sync_space_claims WHERE space = ?1 AND claim = ?2",
            rusqlite::params![space.0.as_slice(), claim.as_slice()],
            |r| r.get(0),
        )
        .optional()?)
}

/// Forgets the claims no device can follow any more: 24 hours after the later of its first
/// sight here and 7 days after its `signed_at`, the last first sight a device accepts
/// without a co-signature. A claim the chain
/// stopped is kept until then too: a `Takeover` resting on it can still win a race against
/// the entry that stopped it (A1.4), and its first sight here must not start again. Returns
/// how many it forgets.
pub fn settle(conn: &rusqlite::Connection, chain: &Chain, now_ms: i64) -> Result<usize> {
    let space = chain.space();
    let mut stmt =
        conn.prepare("SELECT claim, bytes, first_seen FROM sync_space_claims WHERE space = ?1")?;
    let rows = stmt
        .query_map([space.0.as_slice()], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut n = 0;
    for (hash, bytes, first) in rows {
        let c = read(&bytes)?;
        // A co-signed claim first seen late ([`check_with_takeover`]) is kept through its wait.
        let last = c.signed_at.saturating_add(MAX_AGE_MS).max(first);
        if now_ms > last.saturating_add(WAIT_MS) {
            n += conn.execute(
                "DELETE FROM sync_space_claims WHERE space = ?1 AND claim = ?2",
                rusqlite::params![space.0.as_slice(), hash],
            )?;
        }
    }
    Ok(n)
}

/// How many hours before `first_seen` the claim was dated, if more than 10 minutes. Shown by
/// a device that was online when `signed_at` passed (A1.2 step 4).
pub fn dated_back_hours(signed_at: i64, first_seen: i64) -> Option<i64> {
    let gap = first_seen.saturating_sub(signed_at);
    (gap > 10 * MINUTE_MS).then_some(gap / HOUR_MS)
}

/// What a device shows once it accepts a claim. With reason `lost`, the steward's coming back
/// doesn't stop the takeover by itself (A1.4), so the notice doesn't say it does.
pub fn claim_notice(backup: &str, steward_device: &str, change: &str, reason: Reason) -> String {
    match reason {
        Reason::Offline => format!(
            "{backup} will take over as steward unless {steward_device} comes online. \
             Waiting: {change}."
        ),
        Reason::Lost => format!(
            "{backup} says {steward_device} is lost and will take over as steward. Waiting: \
             {change}."
        ),
    }
}

/// What a device shows when a claim was dated well before it arrived.
pub fn dated_back_notice(backup: &str, hours: i64) -> String {
    let hours = match hours {
        1 => "1 hour".to_owned(),
        n => format!("{n} hours"),
    };
    format!("{backup} dated its claim {hours} before this device received it.")
}

/// The activity line for a `SetStandby` that names a device.
pub fn named_notice(backup: &str) -> String {
    format!("{backup} is the backup owner")
}

/// The membership screen's line in a space with no backup owner.
pub fn none_notice(steward_device: &str) -> String {
    format!(
        "Membership changes stop while {steward_device} is offline. Add a backup owner so \
         they don't."
    )
}

#[cfg(test)]
mod tests;
