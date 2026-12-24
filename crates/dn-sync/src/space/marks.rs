//! Urgent removal (ADR-0035 Amendment A2): an owner marks a member removed, or a member marks
//! one of its own devices, and every honest device stops delivering to the target as soon as
//! it accepts the mark, before the steward confirms.
//!
//! **A mark is a space change**: one append to the `removal_mark` collection ([`op`]),
//! holding the target and the signed removal request itself, so the steward can apply it from
//! the mark alone. It is judged under §8 like any change ([`super::verdict::judge`] calls
//! [`needs`]): the author's role at the change's `head`, lowered by later cutoffs. Who may
//! make one (a §7 row):
//! - an owner, for any member except the steward's member;
//! - any member, for one of its own devices, except the steward device.
//!
//! The request must name the same target and be signed by the same device; otherwise the
//! mark, and with it the whole change, is refused.
//!
//! **A device that accepts a mark** ([`keep`]) stops delivering to the target's devices and
//! holds their changes ([`marked`], through [`super::removal::withheld`]). It doesn't rotate
//! its mailbox; the removal does that. It doesn't act on a mark whose target is the steward's
//! member or device at its own head, whatever the mark's `head` said: that changes only what
//! it holds, never a verdict.
//!
//! **A mark has no time limit.** It ends only through the chain ([`settle`]):
//! - **confirmed:** an entry answers its request, or removes its target, and §6's cutoff
//!   decides;
//! - **dismissed:** a `DismissRemoval` names it, written by a steward that isn't its target;
//! - **refused after all:** a cutoff of its author below the mark's `seq` takes away the
//!   right it carried (§8);
//! - **superseded:** the chain applied another request for the same removal, so the steward
//!   would refuse this one.
//!
//! **Limits:** a change carries at most [`MAX_PER_CHANGE`] marks, and a device keeps one live
//! mark per author and target ([`keep`]); a later one by the same author for the same target
//! isn't kept while the first stands.
//!
//! The steward answers a mark's request with [`super::request::check_marked`], which ignores
//! the request's expiry: the mark's time is fixed by its acceptance.

use super::change::Opened;
use super::removal::Target;
use super::request::{Ask, SignedRequest};
use super::verdict::{Verdict, author_role, judge};
use super::{Chain, MemberId, Role};
use crate::b64;
use crate::change::Op;
use crate::identity::DeviceId;
use crate::{Result, SyncError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The append collection marks are written to.
pub const COLLECTION: &str = "removal_mark";

/// The most marks one change carries; a change with more is refused whole.
pub const MAX_PER_CHANGE: usize = 8;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum TargetWire {
    Member(String),
    Device(String),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RequestWire {
    bytes: String,
    signature: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkWire {
    target: TargetWire,
    request: RequestWire,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A mark, as read from its operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mark {
    pub target: Target,
    pub request: SignedRequest,
}

/// The operation that marks `target` removed, carrying the signed removal `request`. Its id
/// is the request's hash, so one request makes one mark.
pub fn op(target: Target, request: &SignedRequest) -> Op {
    let target = match target {
        Target::Member(m) => TargetWire::Member(m.to_hex()),
        Target::Device(d) => TargetWire::Device(d.to_hex()),
    };
    let value = serde_json::to_value(MarkWire {
        target,
        request: RequestWire {
            bytes: b64::encode(&request.bytes),
            signature: b64::encode(&request.signature),
        },
    })
    .expect("a mark is plain JSON");
    Op::Append {
        collection: COLLECTION.into(),
        id: hex(&request.hash()),
        value,
    }
}

/// Reads a `removal_mark` append; `None` for any other operation.
pub(crate) fn read(op: &Op) -> Option<std::result::Result<Mark, &'static str>> {
    let Op::Append {
        collection,
        id,
        value,
    } = op
    else {
        return None;
    };
    if collection != COLLECTION {
        return None;
    }
    Some((|| {
        let w: MarkWire =
            serde_json::from_value(value.clone()).map_err(|_| "an unreadable removal mark")?;
        let target = match w.target {
            TargetWire::Member(m) => {
                Target::Member(MemberId::from_hex(&m).ok_or("a removal mark's bad member id")?)
            }
            TargetWire::Device(d) => Target::Device(
                DeviceId::from_hex(&d)
                    .filter(|x| x.to_hex() == d)
                    .ok_or("a removal mark's bad device id")?,
            ),
        };
        let request = SignedRequest {
            bytes: b64::decode(&w.request.bytes).ok_or("a removal mark's bad request")?,
            signature: b64::decode_array::<64>(&w.request.signature)
                .ok_or("a removal mark's bad request")?,
        };
        if *id != hex(&request.hash()) {
            return Err("a removal mark's id is its request's hash");
        }
        Ok(Mark { target, request })
    })())
}

/// The least role that may make `mark`, judged at `head_pos` like everything in a change
/// (§8), or why none may. `author` and `member` are the change's author and its member.
pub(crate) fn needs(
    chain: &Chain,
    mark: &Mark,
    head_pos: u64,
    author: DeviceId,
    member: MemberId,
) -> std::result::Result<Role, &'static str> {
    let keys = chain.device(author).ok_or("unknown author")?.keys;
    keys.verify_strict(&mark.request.bytes, &mark.request.signature)
        .map_err(|_| "a removal mark's request isn't signed by its author")?;
    let request = super::request::read(&mark.request.bytes)
        .map_err(|_| "a removal mark's request is malformed")?;
    let names = match mark.target {
        Target::Member(m) => request.ask == Ask::RemoveMember { member: m.to_hex() },
        Target::Device(d) => request.ask == Ask::RemoveDevice { device: d.to_hex() },
    };
    if request.space != chain.space() || request.signer != author || !names {
        return Err("a removal mark's request names another target, signer or space");
    }
    // What the steward checks without a clock is checked here too, so a mark whose request
    // could never be applied is refused whole rather than holding until it is dismissed.
    let lifetime = request.expires_at.checked_sub(request.signed_at);
    if lifetime.is_none_or(|l| l <= 0 || l > super::request::MAX_LIFETIME_MS) {
        return Err("a removal mark's request lives 7 days at most");
    }
    if request.replaces.is_some() {
        return Err("a removal mark's request replaces nothing");
    }
    let steward = chain
        .steward_at_pos(head_pos)
        .ok_or("no steward at that head")?;
    let steward_member = chain.device(steward).map(|d| d.member);
    match mark.target {
        Target::Member(m) => {
            if chain.role_at(m, head_pos).is_none() {
                return Err("a removal mark names someone who wasn't a member");
            }
            if Some(m) == steward_member {
                return Err("nobody marks the steward's member removed");
            }
            Ok(Role::Owner)
        }
        Target::Device(d) => {
            let device = chain
                .device(d)
                .ok_or("a removal mark names an unknown device")?;
            let current = device.added_at <= head_pos
                && !chain
                    .cutoffs(d)
                    .iter()
                    .any(|c| c.pos <= head_pos && c.role.is_none());
            if !current || device.member != member {
                return Err("a member marks only its own devices removed");
            }
            if d == steward {
                return Err("nobody marks the steward device removed");
            }
            Ok(Role::Viewer)
        }
    }
}

pub(crate) const MIGRATION: &str = "
-- Urgent removal marks this device accepted (ADR-0035 Amendment A2), until the chain ends
-- them. `needs` is the role the mark required at its head, kept to judge it again.
CREATE TABLE sync_space_marks (
    space    BLOB    NOT NULL CHECK (length(space) = 16),
    request  BLOB    NOT NULL CHECK (length(request) = 32),
    author   BLOB    NOT NULL CHECK (length(author) = 16),
    seq      INTEGER NOT NULL,
    head_pos INTEGER NOT NULL,
    needs    TEXT    NOT NULL,
    member   BLOB    CHECK (length(member) = 16),
    device   BLOB    CHECK (length(device) = 16),
    PRIMARY KEY (space, request),
    CHECK ((member IS NULL) <> (device IS NULL))
) WITHOUT ROWID;
";

pub(crate) fn role_text(r: Role) -> &'static str {
    match r {
        Role::Viewer => "viewer",
        Role::Commenter => "commenter",
        Role::Editor => "editor",
        Role::Owner => "owner",
    }
}

pub(crate) fn parse_role(t: &str) -> Result<Role> {
    match t {
        "viewer" => Ok(Role::Viewer),
        "commenter" => Ok(Role::Commenter),
        "editor" => Ok(Role::Editor),
        "owner" => Ok(Role::Owner),
        _ => Err(SyncError::Protocol("a damaged removal mark")),
    }
}

/// Keeps the marks in a change this device accepts. The change is judged again here, so only
/// an accepted change's marks are kept; a change judged later (held while this device's
/// chain catches up) is passed here again once it is accepted. Returns how many it keeps.
pub fn keep(conn: &rusqlite::Connection, chain: &Chain, opened: &Opened) -> Result<usize> {
    if judge(chain, opened)? != Verdict::Accept {
        return Ok(0);
    }
    let c = &opened.change;
    let author = c.change.author;
    let member = chain.device(author).ok_or(SyncError::UnknownDevice)?.member;
    // Where `judge` judged it: a change made on a branch this device voided counts at the
    // last entry the branches share.
    let head_pos = chain.voided_base(&c.head).unwrap_or(c.head_pos);
    let mut n = 0;
    for op in &c.change.ops {
        let Some(mark) = read(op) else { continue };
        let mark = mark.map_err(SyncError::Protocol)?;
        let needs = needs(chain, &mark, head_pos, author, member).map_err(SyncError::Protocol)?;
        let live = kept(conn, chain)?
            .into_iter()
            .any(|k| k.author == author && k.target == mark.target && !ended(chain, &k));
        if live {
            continue;
        }
        let (m, d) = match mark.target {
            Target::Member(m) => (Some(m.0.to_vec()), None),
            Target::Device(d) => (None, Some(d.0.to_vec())),
        };
        n += conn.execute(
            "INSERT INTO sync_space_marks (space, request, author, seq, head_pos, needs, member, device)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
            rusqlite::params![
                chain.space().0.as_slice(),
                mark.request.hash().as_slice(),
                author.0.as_slice(),
                i64::try_from(c.change.seq).map_err(|_| SyncError::Protocol("bad seq"))?,
                i64::try_from(head_pos).map_err(|_| SyncError::Protocol("bad head"))?,
                role_text(needs),
                m,
                d
            ],
        )?;
    }
    Ok(n)
}

struct Kept {
    request: [u8; 32],
    author: DeviceId,
    seq: u64,
    head_pos: u64,
    needs: Role,
    target: Target,
}

fn kept(conn: &rusqlite::Connection, chain: &Chain) -> Result<Vec<Kept>> {
    let mut stmt = conn.prepare(
        "SELECT request, author, seq, head_pos, needs, member, device FROM sync_space_marks
         WHERE space = ?1",
    )?;
    let rows = stmt.query_map([chain.space().0.as_slice()], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Vec<u8>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<Vec<u8>>>(5)?,
            r.get::<_, Option<Vec<u8>>>(6)?,
        ))
    })?;
    let damaged = || SyncError::Protocol("a damaged removal mark");
    let mut out = Vec::new();
    for row in rows {
        let (request, author, seq, head_pos, needs, member, device) = row?;
        out.push(Kept {
            request: request.try_into().map_err(|_| damaged())?,
            author: DeviceId(author.try_into().map_err(|_| damaged())?),
            seq: u64::try_from(seq).map_err(|_| damaged())?,
            head_pos: u64::try_from(head_pos).map_err(|_| damaged())?,
            needs: parse_role(&needs)?,
            target: match (member, device) {
                (Some(m), None) => Target::Member(MemberId(m.try_into().map_err(|_| damaged())?)),
                (None, Some(d)) => Target::Device(DeviceId(d.try_into().map_err(|_| damaged())?)),
                _ => return Err(damaged()),
            },
        });
    }
    Ok(out)
}

/// Whether the chain has ended the mark of `request` against `target`, whoever made it:
/// confirmed (its request answered or its target removed), dismissed by a steward that isn't
/// its target, or superseded by another request for the same removal. A pending rekey is
/// temporary and ends nothing.
pub(crate) fn ended_by_chain(chain: &Chain, target: Target, request: &[u8; 32]) -> bool {
    let superseded = target
        .ask()
        .scope()
        .is_some_and(|(kind, t)| chain.applied_nonce(kind, &t).is_some());
    chain.answered(request) || target.gone(chain) || target.dismissed(chain, request) || superseded
}

/// Whether the chain has ended a kept mark ([`ended_by_chain`]), or its author's right to it
/// was taken away on judging it again.
fn ended(chain: &Chain, k: &Kept) -> bool {
    let still_allowed =
        author_role(chain, k.author, k.head_pos, k.seq).is_some_and(|r| r >= k.needs);
    ended_by_chain(chain, k.target, &k.request) || !still_allowed
}

/// The current devices of every standing mark this device accepted, except a mark against
/// the steward's member or device at this device's own head. This device delivers nothing to
/// them and holds their changes.
pub fn marked(conn: &rusqlite::Connection, chain: &Chain) -> Result<BTreeSet<DeviceId>> {
    let steward = chain.steward();
    let steward_member = chain.device(steward).map(|d| d.member);
    let mut out = BTreeSet::new();
    for k in kept(conn, chain)? {
        let against_steward = match k.target {
            Target::Member(m) => Some(m) == steward_member,
            Target::Device(d) => d == steward,
        };
        if ended(chain, &k) || against_steward {
            continue;
        }
        out.extend(k.target.devices(chain)?);
    }
    Ok(out)
}

/// Forgets the marks the chain has ended. Returns how many. The marks' changes stay applied
/// changes, compacted like any other.
pub fn settle(conn: &rusqlite::Connection, chain: &Chain) -> Result<usize> {
    let mut n = 0;
    for k in kept(conn, chain)? {
        if ended(chain, &k) {
            n += conn.execute(
                "DELETE FROM sync_space_marks WHERE space = ?1 AND request = ?2",
                rusqlite::params![chain.space().0.as_slice(), k.request.as_slice()],
            )?;
        }
    }
    Ok(n)
}

/// Whether this device accepted a standing mark against `device` or its member whose `head`
/// is at or before `upto`: such a mark against a standby keeps this device from following
/// its `Takeover` (A1.2 step 5).
pub(crate) fn against(
    conn: &rusqlite::Connection,
    chain: &Chain,
    device: DeviceId,
    upto: u64,
) -> Result<bool> {
    let member = chain.device(device).map(|d| d.member);
    Ok(kept(conn, chain)?.iter().any(|k| {
        let names = match k.target {
            Target::Member(m) => Some(m) == member,
            Target::Device(d) => d == device,
        };
        names && k.head_pos <= upto && !ended(chain, k)
    }))
}

/// What a device shows once it accepts a mark (A2.2).
pub fn notice(owner: &str, member: &str, steward_device: &str) -> String {
    format!(
        "{owner} removed {member}. Waiting for {steward_device} to confirm. This device has \
         stopped sending {member} changes."
    )
}

#[cfg(test)]
mod tests;
