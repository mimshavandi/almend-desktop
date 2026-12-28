//! Requests to the steward (ADR-0035 §3): how a member asks for a membership change, and how
//! the steward checks, answers or refuses it.
//!
//! **A request** is a signed message in ADR-0014 §6a's envelope shape: `dn-space-request v1`,
//! a newline and one canonical JSON object with `space`, `signer`, `signed_at`, `nonce`,
//! `replaces`, `expires_at` (at most 7 days after `signed_at`), `kind` and the kind's own
//! fields. It is signed by the requester's space identity and travels through the steward's
//! request mailbox, which grants delivery to every member device ([`grantees`]).
//!
//! **The steward's checks** ([`check`]), in order: the form; the space; the signer is a
//! current device and the signature is strict; the times; the request's hash isn't answered
//! in the chain already; its (`signer`, `nonce`) isn't in the nonce table; `replaces` is the
//! nonce last applied for this kind and target (otherwise `superseded`); and the signer's
//! role may ask for it:
//! - any member may leave, add a device of its own and remove a device of its own;
//! - owners may invite, remove anyone, change roles and ask for a new key;
//! - only the steward's own member may name or clear the backup owner (Amendment A1.1).
//!
//! What the chain itself refuses (the steward's own member removed or demoted, a role set to
//! the one it has) is refused here too, before anything is written. The steward answers with
//! chain entries that name the request's hash and nonce ([`Answer`]), or with a signed
//! [`Refusal`] sent to the requester's sync mailbox. The sender resends until one comes.

use super::chain::{Answer, SignedMessage};
use super::{Chain, Mailbox, MemberId, Role, SpaceId};
use crate::b64;
use crate::identity::{DeviceId, DeviceKeys, PublicIdentity};
use crate::signed::lower_hex;
use crate::{Result, SyncError};
use aws_lc_rs::digest::{SHA256, digest};
use dn_plugin_api::canonical_json;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const REQUEST_PREFIX: &[u8] = b"dn-space-request v1\n";
const REFUSAL_PREFIX: &[u8] = b"dn-space-refusal v1\n";
/// The most a request may be: an invitation's keys and mailbox fit well within it.
const MAX_REQUEST: usize = 8 * 1024;
/// The longest a request may stay valid.
pub const MAX_LIFETIME_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// How far ahead of the steward's clock `signed_at` may be.
pub const CLOCK_SKEW_MS: i64 = 10 * 60 * 1000;

/// What is asked, with its own fields.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Ask {
    /// A new member and its first device (answered by `AddMember`, then `AddDevice`).
    Invite {
        name: String,
        role: Role,
        device: String,
        device_kind: String,
        mailbox: Mailbox,
    },
    /// Another device of the signer's own member.
    AddDevice {
        keys: String,
        device_kind: String,
        mailbox: Mailbox,
    },
    RemoveDevice {
        device: String,
    },
    /// Leaving, when `member` is the signer's own.
    RemoveMember {
        member: String,
    },
    SetRole {
        member: String,
        role: Role,
    },
    /// A new space key. A struct variant, so a field added to it is refused.
    Rotate {},
    /// Names the backup owner with its signed statement, or clears it (both `None`).
    SetStandby {
        standby: Option<String>,
        statement: Option<SignedMessage>,
    },
}

impl Ask {
    /// The kind and target `replaces` is scoped to; `None` for an invitation, which has no
    /// earlier request to replace.
    pub(crate) fn scope(&self) -> Option<(&'static str, String)> {
        match self {
            Ask::Invite { .. } => None,
            Ask::AddDevice { keys, .. } => Some(("add_device", keys.clone())),
            Ask::RemoveDevice { device } => Some(("remove_device", device.clone())),
            Ask::RemoveMember { member } => Some(("remove_member", member.clone())),
            Ask::SetRole { member, .. } => Some(("set_role", member.clone())),
            Ask::Rotate {} => Some(("rotate", String::new())),
            Ask::SetStandby { .. } => Some(("set_standby", String::new())),
        }
    }
}

/// A request as read from its signed bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub space: SpaceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    pub replaces: Option<[u8; 16]>,
    pub expires_at: i64,
    pub ask: Ask,
}

/// A request's signed bytes and signature, as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignedRequest {
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

impl SignedRequest {
    /// SHA-256 of the bytes and the signature: what an answering entry names.
    pub fn hash(&self) -> [u8; 32] {
        let mut input = self.bytes.clone();
        input.extend_from_slice(&self.signature);
        let mut h = [0u8; 32];
        h.copy_from_slice(digest(&SHA256, &input).as_ref());
        h
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Signs a request as `me`, this device's space identity. A fresh random nonce is used.
pub fn sign(
    me: &DeviceKeys,
    space: &SpaceId,
    ask: Ask,
    replaces: Option<[u8; 16]>,
    signed_at: i64,
    expires_at: i64,
) -> Result<SignedRequest> {
    let mut nonce = [0u8; 16];
    aws_lc_rs::rand::fill(&mut nonce).map_err(|_| SyncError::Crypto("random"))?;
    let Value::Object(mut fields) =
        serde_json::to_value(&ask).map_err(|_| SyncError::Protocol("encode request"))?
    else {
        return Err(SyncError::Protocol("encode request"));
    };
    fields.insert("space".into(), b64::encode(&space.0).into());
    fields.insert("signer".into(), me.id().to_hex().into());
    fields.insert("signed_at".into(), signed_at.into());
    fields.insert("nonce".into(), hex(&nonce).into());
    fields.insert("replaces".into(), replaces.map(|r| hex(&r)).into());
    fields.insert("expires_at".into(), expires_at.into());
    let mut bytes = REQUEST_PREFIX.to_vec();
    bytes.extend(
        canonical_json(&Value::Object(fields))
            .map_err(|_| SyncError::Protocol("encode request"))?,
    );
    Ok(SignedRequest {
        signature: me.sign(&bytes),
        bytes,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeWire {
    space: String,
    signer: String,
    signed_at: i64,
    nonce: String,
    replaces: Option<String>,
    expires_at: i64,
}

/// Reads a request's bytes: the size, the label, one object in canonical form, the envelope's
/// fields (each present, `replaces` as `null` or a nonce) and exactly the kind's own fields.
/// The signature isn't checked here.
pub fn read(bytes: &[u8]) -> std::result::Result<Request, String> {
    if bytes.len() > MAX_REQUEST {
        return Err(format!(
            "it's {} bytes; the most is {MAX_REQUEST}",
            bytes.len()
        ));
    }
    let body = bytes
        .strip_prefix(REQUEST_PREFIX)
        .ok_or("it doesn't start with `dn-space-request v1` and a newline")?;
    let value: Value = serde_json::from_slice(body).map_err(|_| "it isn't one JSON value")?;
    let Value::Object(mut fields) = value else {
        return Err("it isn't a JSON object".into());
    };
    let again = canonical_json(&Value::Object(fields.clone())).map_err(|e| e.message)?;
    if again != body {
        return Err("it isn't in canonical JSON".into());
    }
    let mut own = Map::new();
    for key in [
        "space",
        "signer",
        "signed_at",
        "nonce",
        "replaces",
        "expires_at",
    ] {
        let v = fields.remove(key).ok_or(format!("`{key}` is missing"))?;
        own.insert(key.into(), v);
    }
    let w: EnvelopeWire = serde_json::from_value(Value::Object(own)).map_err(|e| e.to_string())?;
    let ask: Ask = serde_json::from_value(Value::Object(fields)).map_err(|e| e.to_string())?;
    Ok(Request {
        space: crate::change::GroupId(
            b64::decode_array::<16>(&w.space).ok_or("`space` isn't a space id")?,
        ),
        signer: DeviceId(lower_hex(&w.signer, "signer")?),
        signed_at: w.signed_at,
        nonce: lower_hex(&w.nonce, "nonce")?,
        replaces: w
            .replaces
            .as_deref()
            .map(|r| lower_hex(r, "replaces"))
            .transpose()?,
        expires_at: w.expires_at,
        ask,
    })
}

/// Why the steward refused a request. [`Refused::code`] is what the signed refusal says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    Malformed(String),
    OtherSpace,
    NotAMember,
    BadSignature,
    /// Past `expires_at`, or signed further ahead of the steward's clock than it allows.
    Expired,
    FromTheFuture,
    /// An entry already answers it: the sender sees the answer in the chain.
    AlreadyAnswered,
    /// The (`signer`, `nonce`) pair was used.
    Replayed,
    /// `replaces` isn't the nonce last applied for this kind and target.
    Superseded,
    /// The signer's role may not ask for it.
    NotAllowed,
    /// It can't be done as asked; says why.
    Invalid(&'static str),
    /// A removal waits for its rotation and new request mailbox; send it again later.
    RekeyPending,
    /// The same request (signer and nonce) was refused before, for this reason.
    Again(String),
}

impl Refused {
    pub fn code(&self) -> &str {
        match self {
            Refused::Malformed(_) => "malformed",
            Refused::OtherSpace => "other_space",
            Refused::NotAMember => "not_a_member",
            Refused::BadSignature => "bad_signature",
            Refused::Expired => "expired",
            Refused::FromTheFuture => "from_the_future",
            Refused::AlreadyAnswered => "already_answered",
            Refused::Replayed => "replayed",
            Refused::Superseded => "superseded",
            Refused::NotAllowed => "not_allowed",
            Refused::Invalid(_) => "invalid",
            Refused::RekeyPending => "rekey_pending",
            Refused::Again(code) => code,
        }
    }

    /// Whether a sender can't change the outcome by sending the same request later: the
    /// steward then keeps its nonce with this reason ([`record_nonce`]).
    pub fn is_final(&self) -> bool {
        matches!(
            self,
            Refused::Superseded | Refused::NotAllowed | Refused::Invalid(_)
        )
    }
}

/// A refusal, with the request to keep in the nonce table when there is one to keep: only a
/// request whose signer and signature checked, refused for a reason that doesn't pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rejected {
    pub why: Refused,
    pub record: Option<Request>,
}

impl From<Refused> for Rejected {
    fn from(why: Refused) -> Self {
        Rejected { why, record: None }
    }
}

/// What the nonce table holds for a (`signer`, `nonce`) pair.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    New,
    /// Answered.
    Applied,
    /// Refused, for this reason.
    Refused(String),
}

/// A request that passed every check, with what its answer names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub request: Request,
    pub answer: Answer,
}

/// The steward's checks (see the module's docs), against the chain and the nonce table as
/// they stand, and its clock `now_ms`. `seen` reads the nonce table ([`nonce_seen`]). A
/// request refused before is refused again for the same reason ([`Refused::Again`]).
pub fn check(
    chain: &Chain,
    signed: &SignedRequest,
    now_ms: i64,
    seen: impl FnOnce(DeviceId, &[u8; 16]) -> Result<Seen>,
) -> Result<std::result::Result<Checked, Rejected>> {
    check_at(chain, signed, Some(now_ms), seen)
}

/// [`check`] for the removal request an urgent removal mark carries (Amendment A2.3):
/// `request` must be the request of a mark in `opened`, a change this chain accepts. Its
/// times aren't checked against the clock: the mark's time is fixed by its acceptance, so a
/// mark outlives its request's `expires_at`.
pub fn check_marked(
    chain: &Chain,
    opened: &super::change::Opened,
    request: &[u8; 32],
    seen: impl FnOnce(DeviceId, &[u8; 16]) -> Result<Seen>,
) -> Result<std::result::Result<Checked, Rejected>> {
    if super::verdict::judge(chain, opened)? != super::verdict::Verdict::Accept {
        return Err(SyncError::Protocol("not a change this chain accepts"));
    }
    let mark = opened
        .change
        .change
        .ops
        .iter()
        .filter_map(super::marks::read)
        .filter_map(std::result::Result::ok)
        .find(|m| m.request.hash() == *request)
        .ok_or(SyncError::Protocol("that change carries no such mark"))?;
    if super::marks::ended_by_chain(chain, mark.target, request) {
        return Ok(Err(
            Refused::Invalid("a removal mark the chain has ended").into()
        ));
    }
    check_at(chain, &mark.request, None, seen)
}

fn check_at(
    chain: &Chain,
    signed: &SignedRequest,
    now_ms: Option<i64>,
    seen: impl FnOnce(DeviceId, &[u8; 16]) -> Result<Seen>,
) -> Result<std::result::Result<Checked, Rejected>> {
    let r = match read(&signed.bytes) {
        Ok(r) => r,
        Err(why) => return Ok(Err(Refused::Malformed(why).into())),
    };
    if r.space != chain.space() {
        return Ok(Err(Refused::OtherSpace.into()));
    }
    let Some(signer) = chain.device(r.signer).filter(|d| d.removed.is_none()) else {
        return Ok(Err(Refused::NotAMember.into()));
    };
    if signer
        .keys
        .verify_strict(&signed.bytes, &signed.signature)
        .is_err()
    {
        return Ok(Err(Refused::BadSignature.into()));
    }
    let lifetime = r.expires_at.checked_sub(r.signed_at);
    if lifetime.is_none_or(|l| l <= 0 || l > MAX_LIFETIME_MS) {
        return Ok(Err(Refused::Malformed(
            "`expires_at` is after `signed_at`, by 7 days at most".into(),
        )
        .into()));
    }
    if let Some(now_ms) = now_ms {
        if r.signed_at > now_ms.saturating_add(CLOCK_SKEW_MS) {
            return Ok(Err(Refused::FromTheFuture.into()));
        }
        if now_ms > r.expires_at {
            return Ok(Err(Refused::Expired.into()));
        }
    }
    let hash = signed.hash();
    if chain.answered(&hash) {
        return Ok(Err(Refused::AlreadyAnswered.into()));
    }
    if chain.nonce_applied(&r.nonce) {
        return Ok(Err(Refused::Replayed.into()));
    }
    match seen(r.signer, &r.nonce)? {
        Seen::New => {}
        Seen::Applied => return Ok(Err(Refused::Replayed.into())),
        Seen::Refused(code) => return Ok(Err(Refused::Again(code).into())),
    }
    if let Err(why) = holds_now(chain, signer.member, &r) {
        let record = why.is_final().then(|| r.clone());
        return Ok(Err(Rejected { why, record }));
    }
    Ok(Ok(Checked {
        answer: Answer {
            request: b64::encode(&hash),
            nonce: b64::encode(&r.nonce),
        },
        request: r,
    }))
}

/// The checks that depend on the chain's current state, after the request's own: no rekey
/// pending, not superseded, and allowed.
fn holds_now(chain: &Chain, member: MemberId, r: &Request) -> std::result::Result<(), Refused> {
    if chain.rekey_pending() {
        return Err(Refused::RekeyPending);
    }
    if let Some((kind, target)) = r.ask.scope()
        && chain.applied_nonce(kind, &target) != r.replaces
    {
        return Err(Refused::Superseded);
    }
    if r.ask.scope().is_none() && r.replaces.is_some() {
        return Err(Refused::Superseded);
    }
    allowed(chain, member, &r.ask)
}

/// [`check`]'s verdict on a checked request, again, against the chain as it stands now: what
/// the steward runs just before it writes the answer, so a change to the chain since the
/// check (a role lowered, the signer removed, the target gone) can't authorise a stale
/// request. Its times and the nonce table aren't checked again.
pub fn recheck(chain: &Chain, checked: &Checked) -> std::result::Result<(), Refused> {
    let r = &checked.request;
    let signer = chain
        .device(r.signer)
        .filter(|d| d.removed.is_none())
        .ok_or(Refused::NotAMember)?;
    let hash =
        b64::decode_array::<32>(&checked.answer.request).ok_or(Refused::Invalid("bad hash"))?;
    if chain.answered(&hash) {
        return Err(Refused::AlreadyAnswered);
    }
    if chain.nonce_applied(&r.nonce) {
        return Err(Refused::Replayed);
    }
    holds_now(chain, signer.member, r)
}

/// Whether `member` may ask for `ask`, and whether the chain can do it as asked.
pub(crate) fn allowed(
    chain: &Chain,
    member: MemberId,
    ask: &Ask,
) -> std::result::Result<(), Refused> {
    let role = chain
        .member(member)
        .filter(|m| !m.removed)
        .map(|m| m.role)
        .ok_or(Refused::NotAMember)?;
    let owner = role == Role::Owner;
    let steward_member = chain.device(chain.steward()).map(|d| d.member);
    let target_member = |text: &str| {
        MemberId::from_hex(text)
            .filter(|m| chain.member(*m).is_some_and(|m| !m.removed))
            .ok_or(Refused::Invalid("not a current member"))
    };
    let target_device = |text: &str| {
        DeviceId::from_hex(text)
            .filter(|d| d.to_hex() == text)
            .and_then(|d| {
                chain
                    .device(d)
                    .filter(|x| x.removed.is_none())
                    .map(|x| (d, x))
            })
            .ok_or(Refused::Invalid("not a current device"))
    };
    let new_device = |keys: &str, kind: &str, mailbox: &Mailbox| {
        let keys = b64::decode_array::<64>(keys)
            .map(|k| PublicIdentity::from_bytes(&k))
            .ok_or(Refused::Invalid("bad device keys"))?;
        if chain.check_new_device(&keys).is_err() {
            return Err(Refused::Invalid(
                "that device or its key was in the space before",
            ));
        }
        if !matches!(kind, "desktop" | "phone" | "node") {
            return Err(Refused::Invalid("bad device kind"));
        }
        mailbox
            .owner()
            .map_err(|_| Refused::Invalid("bad mailbox"))?;
        Ok(())
    };
    match ask {
        Ask::Invite {
            name,
            device,
            device_kind,
            mailbox,
            ..
        } => {
            if !owner {
                return Err(Refused::NotAllowed);
            }
            if crate::devices::clean_name(name).ok().as_deref() != Some(name.as_str()) {
                return Err(Refused::Invalid("bad name"));
            }
            new_device(device, device_kind, mailbox)
        }
        Ask::AddDevice {
            keys,
            device_kind,
            mailbox,
        } => new_device(keys, device_kind, mailbox),
        Ask::RemoveDevice { device } => {
            let (id, d) = target_device(device)?;
            if d.member != member && !owner {
                return Err(Refused::NotAllowed);
            }
            if id == chain.steward() {
                return Err(Refused::Invalid(
                    "the steward device can't be removed; it hands the role over first",
                ));
            }
            Ok(())
        }
        Ask::RemoveMember { member: target } => {
            let target = target_member(target)?;
            if target != member && !owner {
                return Err(Refused::NotAllowed);
            }
            if Some(target) == steward_member {
                return Err(Refused::Invalid(
                    "the steward's member can't leave or be removed; it hands the role over first",
                ));
            }
            Ok(())
        }
        Ask::SetRole {
            member: target,
            role,
        } => {
            if !owner {
                return Err(Refused::NotAllowed);
            }
            let target = target_member(target)?;
            if Some(target) == steward_member {
                return Err(Refused::Invalid(
                    "the steward's member can't be demoted; it hands the role over first",
                ));
            }
            if chain.member(target).map(|m| m.role) == Some(*role) {
                return Err(Refused::Invalid("that is its role already"));
            }
            Ok(())
        }
        Ask::Rotate {} => {
            if owner {
                Ok(())
            } else {
                Err(Refused::NotAllowed)
            }
        }
        // The steward's choice alone: a backup owner can become steward without anyone
        // else's approval. The chain checks the device and its statement.
        Ask::SetStandby { standby, statement } => {
            if Some(member) != steward_member {
                return Err(Refused::NotAllowed);
            }
            match (standby, statement) {
                (None, None) => Ok(()),
                (Some(device), Some(statement)) => {
                    let (id, _) = target_device(device)?;
                    chain
                        .check_standby(id, statement, None)
                        .map_err(|_| Refused::Invalid("that device can't be the backup owner"))
                }
                _ => Err(Refused::Invalid(
                    "a backup owner is named with its statement",
                )),
            }
        }
    }
}

/// Who the request mailbox grants delivery to: every current member device, whatever its
/// role, so the grants don't tell the Relay who the owners are.
pub fn grantees(chain: &Chain) -> Vec<PublicIdentity> {
    chain.current_devices().map(|(_, d)| d.keys).collect()
}

/// The steward's signed refusal of a request, sent to the requester's sync mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub space: SpaceId,
    /// The refused request's hash.
    pub request: [u8; 32],
    pub reason: String,
    pub bytes: Vec<u8>,
    pub signature: [u8; 64],
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RefusalWire {
    space: String,
    request: String,
    reason: String,
}

/// Signs a refusal of `request` as the steward.
pub fn refuse(
    steward: &DeviceKeys,
    space: &SpaceId,
    request: &[u8; 32],
    why: &Refused,
) -> Result<Refusal> {
    let wire = RefusalWire {
        space: b64::encode(&space.0),
        request: b64::encode(request),
        reason: why.code().into(),
    };
    let value = serde_json::to_value(&wire).map_err(|_| SyncError::Protocol("encode refusal"))?;
    let mut bytes = REFUSAL_PREFIX.to_vec();
    bytes.extend(canonical_json(&value).map_err(|_| SyncError::Protocol("encode refusal"))?);
    Ok(Refusal {
        space: *space,
        request: *request,
        reason: wire.reason,
        signature: steward.sign(&bytes),
        bytes,
    })
}

/// The most a refusal may be, and its reason.
const MAX_REFUSAL: usize = 512;
const MAX_REASON: usize = 32;

/// Reads a refusal: bounded, signed by the chain's current steward, one canonical JSON
/// object, for this space, with a reason of lowercase letters and `_`.
pub fn read_refusal(chain: &Chain, bytes: &[u8], signature: &[u8; 64]) -> Result<ReadRefusal> {
    if bytes.len() > MAX_REFUSAL {
        return Err(SyncError::Protocol("a refusal that is too large"));
    }
    let steward = chain
        .device(chain.steward())
        .ok_or(SyncError::UnknownDevice)?
        .keys;
    steward.verify_strict(bytes, signature)?;
    let body = bytes
        .strip_prefix(REFUSAL_PREFIX)
        .ok_or(SyncError::Protocol("not a refusal"))?;
    let value: Value =
        serde_json::from_slice(body).map_err(|_| SyncError::Protocol("unreadable refusal"))?;
    if canonical_json(&value).ok().as_deref() != Some(body) {
        return Err(SyncError::Protocol("a refusal not in canonical JSON"));
    }
    let w: RefusalWire =
        serde_json::from_value(value).map_err(|_| SyncError::Protocol("unreadable refusal"))?;
    if w.reason.is_empty()
        || w.reason.len() > MAX_REASON
        || !w
            .reason
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b == b'_')
    {
        return Err(SyncError::Protocol("a refusal with a bad reason"));
    }
    let space = crate::change::GroupId(
        b64::decode_array::<16>(&w.space).ok_or(SyncError::Protocol("bad space"))?,
    );
    if space != chain.space() {
        return Err(SyncError::Protocol("a refusal of another space"));
    }
    Ok(ReadRefusal {
        space,
        request: b64::decode_array::<32>(&w.request).ok_or(SyncError::Protocol("bad hash"))?,
        reason: w.reason,
    })
}

/// A refusal [`read_refusal`] checked: signed by the current steward, of this space. Only
/// `read_refusal` makes one, so whatever takes one knows it was checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRefusal {
    space: SpaceId,
    request: [u8; 32],
    reason: String,
}

impl ReadRefusal {
    pub fn space(&self) -> SpaceId {
        self.space
    }

    /// The refused request's hash.
    pub fn request(&self) -> [u8; 32] {
        self.request
    }

    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// Whether the reason is final ([`Refused::is_final`]): the request can't succeed if
    /// sent again.
    pub fn is_final(&self) -> bool {
        matches!(
            self.reason.as_str(),
            "superseded" | "not_allowed" | "invalid"
        )
    }
}

pub(crate) const MIGRATION: &str = "
-- The steward's table of request nonces (ADR-0035 §3): a (signer, nonce) pair is used once,
-- and kept until the request expires. `refused` is the reason code of a refused request,
-- NULL for an answered one.
CREATE TABLE sync_space_request_nonces (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    signer     BLOB    NOT NULL CHECK (length(signer) = 16),
    nonce      BLOB    NOT NULL CHECK (length(nonce) = 16),
    expires_at INTEGER NOT NULL,
    refused    TEXT,
    PRIMARY KEY (space, signer, nonce)
) WITHOUT ROWID;
CREATE INDEX sync_space_request_nonces_expiry ON sync_space_request_nonces (expires_at);
";

/// What the nonce table holds for (`signer`, `nonce`) in `space`.
pub fn nonce_seen(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    signer: DeviceId,
    nonce: &[u8; 16],
) -> Result<Seen> {
    let row: Option<Option<String>> = conn
        .query_row(
            "SELECT refused FROM sync_space_request_nonces WHERE space = ?1 AND signer = ?2 AND nonce = ?3",
            rusqlite::params![space.0.as_slice(), signer.0.as_slice(), nonce.as_slice()],
            |r| r.get(0),
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            e => Err(e),
        })?;
    Ok(match row {
        None => Seen::New,
        Some(None) => Seen::Applied,
        Some(Some(code)) => Seen::Refused(code),
    })
}

/// Keeps a request's nonce: an answered one ([`Checked::request`], `refused` `None`), or one
/// refused for good ([`Rejected::record`], with its reason). Kept until the request expires,
/// but never past `now_ms` plus the longest lifetime and the clock skew, so the table stays
/// bounded by what devices can send in that time.
///
/// The chain isn't in this database, so the two writes aren't atomic: the steward stores the
/// answering entry first and records the nonce after, since [`check`] finds an answered
/// request before a replayed nonce. A crash in between leaves the request answered; one
/// before leaves it to be answered on resend. A refusal is recorded before it is sent.
///
/// A sender that gets `already_answered` or `replayed` reads the chain before taking it as a
/// failure: the request may have been applied.
pub fn record_nonce(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    request: &Request,
    refused: Option<&Refused>,
    now_ms: i64,
) -> Result<()> {
    let keep_until = request
        .expires_at
        .min(now_ms.saturating_add(MAX_LIFETIME_MS + CLOCK_SKEW_MS));
    conn.execute(
        "INSERT INTO sync_space_request_nonces (space, signer, nonce, expires_at, refused) VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            space.0.as_slice(),
            request.signer.0.as_slice(),
            request.nonce.as_slice(),
            keep_until,
            refused.map(|r| r.code().to_owned())
        ],
    )?;
    Ok(())
}

/// Forgets nonces of requests that have expired, which [`check`] refuses anyway.
pub fn prune_nonces(conn: &rusqlite::Connection, now_ms: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM sync_space_request_nonces WHERE expires_at < ?1",
        [now_ms],
    )?)
}

#[cfg(test)]
mod tests;
