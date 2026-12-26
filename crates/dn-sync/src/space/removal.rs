//! Removing a member or one of its devices, and leaving (ADR-0035 §6).
//!
//! 1. **The device that asks** signs a removal request ([`ask`]) and, at once, stops
//!    delivering to the removed devices and holds their new changes: it keeps them as
//!    **pending removals** in its own table until the chain carries them out ([`settle`]),
//!    the steward refuses them for good ([`drop_refused`]), or the user takes them back
//!    ([`cancel`]). A request that expires unanswered keeps holding and is asked again
//!    ([`ask_again`]). Holding never refuses: once the chain has the removal,
//!    its cutoff decides which held changes count (§8).
//! 2. **The steward** answers with `RemoveMember` or `RemoveDevice`, giving the last `seq` it
//!    accepted from each removed device, then `Rotate`, with the new key wrapped only to the
//!    remaining devices, then a new request mailbox, so removed devices lose their grants
//!    ([`answer`]). The three entries are written together or not at all.
//! 3. **Each remaining device that applies the removal** ([`applied_since`]) stops
//!    delivering to the removed devices, seals with the new epoch, and rotates its sync
//!    mailbox with new grants for the remaining devices ([`sync_grantees`]). The removed
//!    devices' changes after their last `seq` are refused by the verdict.
//!
//! **Who receives** is decided in one place, [`delivery_list`]: the chain's current devices,
//! less this device and its pending removals. Fan-out, forwarding and serving all ask it.
//!
//! **Who may ask:** any member for its own devices and for leaving; owners for anyone. The
//! steward's member never leaves and is never removed, so the last owner can't leave (the
//! steward's member is always an owner). Those are the steward's checks on requests
//! ([`super::request::check`]).

use super::chain::Answer;
use super::request::{Ask, Checked, MAX_LIFETIME_MS, ReadRefusal, Refused, SignedRequest, sign};
use super::{Chain, Mailbox, MemberId, SpaceId, StewardChain};
use crate::identity::{DeviceId, DeviceKeys, PublicIdentity};
use crate::{Result, SyncError};
use std::collections::BTreeSet;

/// Whom a removal names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Member(MemberId),
    Device(DeviceId),
}

impl Target {
    pub(crate) fn ask(self) -> Ask {
        match self {
            Target::Member(m) => Ask::RemoveMember { member: m.to_hex() },
            Target::Device(d) => Ask::RemoveDevice { device: d.to_hex() },
        }
    }

    /// Whether the chain has removed the target already (or never had it).
    pub(crate) fn gone(self, chain: &Chain) -> bool {
        match self {
            Target::Member(m) => chain.member(m).is_none_or(|x| x.removed),
            Target::Device(d) => chain.device(d).is_none_or(|x| x.removed.is_some()),
        }
    }

    /// The member the target is, or whose device it is.
    pub(crate) fn member(self, chain: &Chain) -> Option<MemberId> {
        match self {
            Target::Member(m) => Some(m),
            Target::Device(d) => chain.device(d).map(|x| x.member),
        }
    }

    /// Whether a `DismissRemoval` names `request` and was written by a steward that isn't
    /// the target's member or one of its devices (Amendment A2.3): a steward can't dismiss a
    /// removal of itself.
    pub(crate) fn dismissed(self, chain: &Chain, request: &[u8; 32]) -> bool {
        let target = self.member(chain);
        chain
            .dismissed_by(request)
            .any(|by| chain.device(by).map(|d| d.member) != target)
    }

    /// The current devices it removes.
    pub(crate) fn devices(self, chain: &Chain) -> Result<Vec<DeviceId>> {
        let devices: Vec<DeviceId> = match self {
            Target::Member(m) => chain
                .current_devices()
                .filter(|(_, d)| d.member == m)
                .map(|(id, _)| id)
                .collect(),
            Target::Device(d) => chain
                .current_devices()
                .filter(|(id, _)| *id == d)
                .map(|(id, _)| id)
                .collect(),
        };
        match self {
            Target::Member(m) if chain.member(m).is_none_or(|x| x.removed) => {
                Err(SyncError::Protocol("not a current member"))
            }
            Target::Device(_) if devices.is_empty() => {
                Err(SyncError::Protocol("not a current device"))
            }
            _ => Ok(devices),
        }
    }
}

pub(crate) const MIGRATION: &str = "
-- Removal requests this device sent that the chain hasn't carried out yet (ADR-0035 §6):
-- while one is live, this device delivers nothing to its target's devices and holds their
-- new changes. One row per request; a member's devices are read from the chain each time,
-- so a device the member gains meanwhile is covered too.
CREATE TABLE sync_space_pending_removals (
    space      BLOB    NOT NULL CHECK (length(space) = 16),
    request    BLOB    NOT NULL CHECK (length(request) = 32),
    member     BLOB    CHECK (length(member) = 16),
    device     BLOB    CHECK (length(device) = 16),
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (space, request),
    CHECK ((member IS NULL) <> (device IS NULL))
) WITHOUT ROWID;
";

/// Asks for a removal as `me`: signs the request and records it as pending, so delivery to
/// the target stops at once. It replaces nothing: once a removal of a target is applied, the
/// target is gone. The caller sends the request to the steward's request mailbox and resends
/// until it is answered or refused. The request lives `lifetime_ms` (at most 7 days); one
/// that expires unanswered keeps holding, and is asked again ([`expired`], [`ask_again`]).
/// Refused, typed, if `me` may not ask for this removal, or already asked for it.
pub fn ask(
    conn: &rusqlite::Connection,
    chain: &Chain,
    me: &DeviceKeys,
    target: Target,
    now_ms: i64,
    lifetime_ms: i64,
) -> Result<std::result::Result<SignedRequest, Refused>> {
    target.devices(chain)?;
    let member = chain
        .device(me.id())
        .filter(|d| d.removed.is_none())
        .ok_or(SyncError::UnknownDevice)?
        .member;
    if let Err(why) = super::request::allowed(chain, member, &target.ask()) {
        return Ok(Err(why));
    }
    if live(conn, &chain.space())?
        .iter()
        .any(|(_, t)| *t == target)
    {
        return Ok(Err(Refused::Invalid("this removal was asked for already")));
    }
    let request = signed(chain, me, target, now_ms, lifetime_ms)?;
    let (member, device) = match target {
        Target::Member(m) => (Some(m.0.to_vec()), None),
        Target::Device(d) => (None, Some(d.0.to_vec())),
    };
    conn.execute(
        "INSERT INTO sync_space_pending_removals (space, request, member, device, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![
            chain.space().0.as_slice(),
            request.hash().as_slice(),
            member,
            device,
            now_ms.saturating_add(lifetime_ms)
        ],
    )?;
    Ok(Ok(request))
}

fn signed(
    chain: &Chain,
    me: &DeviceKeys,
    target: Target,
    now_ms: i64,
    lifetime_ms: i64,
) -> Result<SignedRequest> {
    if !(1..=MAX_LIFETIME_MS).contains(&lifetime_ms) {
        return Err(SyncError::Protocol("a request lives 7 days at most"));
    }
    sign(
        me,
        &chain.space(),
        target.ask(),
        None,
        now_ms,
        now_ms.saturating_add(lifetime_ms),
    )
}

/// The pending removals whose requests expired unanswered: they still hold, and the caller
/// asks again ([`ask_again`]), or asks the user whether to.
pub fn expired(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    now_ms: i64,
) -> Result<Vec<([u8; 32], Target)>> {
    rows(conn, space, now_ms)
}

/// Asks again for an expired pending removal ([`expired`]): a new request for the same
/// target takes its place in one step, so the hold never lapses.
pub fn ask_again(
    conn: &rusqlite::Connection,
    chain: &Chain,
    me: &DeviceKeys,
    request: &[u8; 32],
    now_ms: i64,
    lifetime_ms: i64,
) -> Result<SignedRequest> {
    let (_, target) = live(conn, &chain.space())?
        .into_iter()
        .find(|(r, _)| r == request)
        .ok_or(SyncError::Protocol("no such pending removal"))?;
    let new = signed(chain, me, target, now_ms, lifetime_ms)?;
    conn.execute(
        "UPDATE sync_space_pending_removals SET request = ?3, expires_at = ?4
         WHERE space = ?1 AND request = ?2",
        rusqlite::params![
            chain.space().0.as_slice(),
            request.as_slice(),
            new.hash().as_slice(),
            now_ms.saturating_add(lifetime_ms)
        ],
    )?;
    Ok(new)
}

/// The removals this device asked for in `space` that still hold, with their requests'
/// hashes.
fn live(conn: &rusqlite::Connection, space: &SpaceId) -> Result<Vec<([u8; 32], Target)>> {
    rows(conn, space, i64::MAX)
}

/// The pending removals in `space` whose requests expire before `before`.
fn rows(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    before: i64,
) -> Result<Vec<([u8; 32], Target)>> {
    let mut stmt = conn.prepare(
        "SELECT request, member, device FROM sync_space_pending_removals
         WHERE space = ?1 AND expires_at < ?2",
    )?;
    let rows = stmt.query_map(rusqlite::params![space.0.as_slice(), before], |r| {
        Ok((
            r.get::<_, Vec<u8>>(0)?,
            r.get::<_, Option<Vec<u8>>>(1)?,
            r.get::<_, Option<Vec<u8>>>(2)?,
        ))
    })?;
    let damaged = || SyncError::Protocol("a damaged pending removal");
    let mut out = Vec::new();
    for row in rows {
        let (request, member, device) = row?;
        let request: [u8; 32] = request.try_into().map_err(|_| damaged())?;
        let target = match (member, device) {
            (Some(m), None) => Target::Member(MemberId(m.try_into().map_err(|_| damaged())?)),
            (None, Some(d)) => Target::Device(DeviceId(d.try_into().map_err(|_| damaged())?)),
            _ => return Err(damaged()),
        };
        out.push((request, target));
    }
    Ok(out)
}

/// The current devices named by a removal this device asked for that still holds.
pub fn pending(conn: &rusqlite::Connection, chain: &Chain) -> Result<BTreeSet<DeviceId>> {
    let mut out = BTreeSet::new();
    for (_, target) in live(conn, &chain.space())? {
        // A target the chain has removed already names no current device.
        out.extend(target.devices(chain).unwrap_or_default());
    }
    Ok(out)
}

/// Forgets the pending removals the chain has carried out or dismissed. Returns how many.
pub fn settle(conn: &rusqlite::Connection, chain: &Chain) -> Result<usize> {
    let space = chain.space();
    let mut n = 0;
    for (request, target) in live(conn, &space)? {
        if target.gone(chain) || target.dismissed(chain, &request) {
            n += forget(conn, &space, &request)?;
        }
    }
    Ok(n)
}

fn forget(conn: &rusqlite::Connection, space: &SpaceId, request: &[u8; 32]) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM sync_space_pending_removals WHERE space = ?1 AND request = ?2",
        rusqlite::params![space.0.as_slice(), request.as_slice()],
    )?)
}

/// Ends the hold of a request the steward refused for good. Only a [`ReadRefusal`] (made by
/// [`super::request::read_refusal`], which checked the steward's signature and the space)
/// ends a hold, so a forged refusal can't bring back delivery, and only a final reason
/// ([`ReadRefusal::is_final`]): a request refused as early, expired, not yet possible, or
/// from a device the steward doesn't know yet keeps holding and is sent again. Returns how
/// many requests it ended (0 or 1).
pub fn drop_refused(conn: &rusqlite::Connection, refusal: &ReadRefusal) -> Result<usize> {
    if !refusal.is_final() {
        return Ok(0);
    }
    forget(conn, &refusal.space(), &refusal.request())
}

/// Takes back a removal this device asked for: delivery to the target resumes. The request
/// may still reach the steward, which applies it if it is valid.
pub fn cancel(conn: &rusqlite::Connection, space: &SpaceId, request: &[u8; 32]) -> Result<usize> {
    forget(conn, space, request)
}

/// Every device this device withholds from in `chain`'s space: its own [`pending`] removals,
/// the standing urgent removal marks it accepted ([`super::marks::marked`]), and the cutoffs
/// of branches it voided ([`super::takeover::held`]). What
/// [`delivery_list`], [`sync_grantees`] and [`holds`] take.
pub fn withheld(conn: &rusqlite::Connection, chain: &Chain) -> Result<BTreeSet<DeviceId>> {
    let mut out = pending(conn, chain)?;
    out.extend(super::marks::marked(conn, chain)?);
    out.extend(super::takeover::held(conn, chain)?);
    Ok(out)
}

/// Whether to hold a change from `author` rather than judge it: a live removal this device
/// asked for names it ([`pending`]). Never a refusal: once the chain has the removal, its
/// cutoff decides which held changes count.
pub fn holds(pending: &BTreeSet<DeviceId>, author: DeviceId) -> bool {
    pending.contains(&author)
}

/// Whom `me` delivers to, and where: the chain's current devices, less `me` and the
/// devices in `pending` ([`pending`]). The one answer fan-out, forwarding and serving use.
pub fn delivery_list(
    chain: &Chain,
    me: DeviceId,
    pending: &BTreeSet<DeviceId>,
) -> Vec<(DeviceId, Mailbox)> {
    chain
        .current_devices()
        .filter(|(id, _)| *id != me && !pending.contains(id))
        .map(|(id, d)| (id, d.mailbox.clone()))
        .collect()
}

/// Whom `me`'s sync mailbox grants delivery to: [`delivery_list`]'s devices.
pub fn sync_grantees(
    chain: &Chain,
    me: DeviceId,
    pending: &BTreeSet<DeviceId>,
) -> Vec<PublicIdentity> {
    chain
        .current_devices()
        .filter(|(id, _)| *id != me && !pending.contains(id))
        .map(|(_, d)| d.keys)
        .collect()
}

/// The steward's answer to a removal request that passed [`super::request::check`]:
/// `RemoveMember` or `RemoveDevice` with the last `seq` it accepted from each removed device
/// (`last_seq`, from its own vector; `None` for a device it never accepted a change from,
/// whose cutoff is then 0, so a silent device can't make its member impossible to remove),
/// `Rotate`, and, once a request mailbox exists, the new one (`new_mailbox`, made by the
/// caller). All of them, or none. The request is checked again against the chain as it
/// stands ([`super::request::recheck`]); if it no longer holds, nothing is written and the
/// reason comes back for the steward's refusal. Devices are caught up once their changes
/// name the last of these entries ([`not_caught_up`]).
pub fn answer(
    sc: &mut StewardChain,
    steward: &DeviceKeys,
    checked: &Checked,
    last_seq: impl Fn(DeviceId) -> Option<u64>,
    new_mailbox: Option<Mailbox>,
) -> Result<std::result::Result<Vec<super::chain::Entry>, Refused>> {
    if let Err(why) = super::request::recheck(sc.chain(), checked) {
        return Ok(Err(why));
    }
    let target = match &checked.request.ask {
        Ask::RemoveMember { member } => {
            Target::Member(MemberId::from_hex(member).ok_or(SyncError::Protocol("bad member id"))?)
        }
        Ask::RemoveDevice { device } => {
            Target::Device(DeviceId::from_hex(device).ok_or(SyncError::Protocol("bad device id"))?)
        }
        _ => return Err(SyncError::Protocol("not a removal request")),
    };
    if sc.chain().request_mailbox().is_some() != new_mailbox.is_some() {
        return Err(SyncError::Protocol(
            "a removal names a new request mailbox once there is one",
        ));
    }
    let before = (
        sc.chain().clone(),
        crate::envelope::GroupKey::from_bytes(sc.key().epoch, sc.key().bytes()),
    );
    let by = checked.request.signer;
    let answers: Option<Answer> = Some(checked.answer.clone());
    let cutoffs: Vec<_> = target
        .devices(sc.chain())?
        .into_iter()
        .map(|d| (d, last_seq(d).unwrap_or(0)))
        .collect();
    let mut entries = match target {
        Target::Member(m) => sc.remove_member(steward, m, by, &cutoffs, answers)?,
        Target::Device(d) => sc.remove_device(steward, d, by, cutoffs[0].1, answers)?,
    }
    .to_vec();
    if let Some(mailbox) = new_mailbox {
        match sc.set_request_mailbox(steward, mailbox) {
            Ok(entry) => entries.push(entry),
            Err(e) => {
                sc.restore(before.0, before.1);
                return Err(e);
            }
        }
    }
    Ok(Ok(entries))
}

/// What the entries after position `since` changed for this device (`me`): whom they
/// removed, and whether the key was rotated. A remaining device that sees removals stops
/// delivering to them, seals with [`Chain::epoch`]'s key, and rotates its sync mailbox for
/// [`sync_grantees`] (dn-sync §10.2). **If `me` is among the removed** (it left, or was
/// removed), it does none of that: it stops syncing the space, and an honest client offers
/// to delete it (§6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub removed: BTreeSet<DeviceId>,
    pub rotated: bool,
    pub me_removed: bool,
}

impl Applied {
    /// Whether this device's sync mailbox must be rotated.
    pub fn rotate_mailbox(&self) -> bool {
        !self.removed.is_empty() && !self.me_removed
    }
}

/// [`Applied`] for the entries after `since`; `epoch_then` is the epoch this device sealed
/// with before them.
pub fn applied_since(chain: &Chain, me: DeviceId, since: u64, epoch_then: u32) -> Applied {
    // A removal is a cutoff that leaves no role.
    let removed: BTreeSet<DeviceId> = chain
        .cut_after(since)
        .into_iter()
        .filter(|d| {
            chain
                .cutoffs(*d)
                .iter()
                .any(|c| c.pos > since && c.role.is_none())
        })
        .collect();
    Applied {
        me_removed: removed.contains(&me),
        removed,
        rotated: chain.epoch() != epoch_then,
    }
}

/// How many remaining devices other than `me` haven't caught up with a removal: whose latest
/// change known here (`latest_head`) names a `head_pos` before `answered_at`, the position of
/// the last entry of the steward's answer (its new request mailbox, or its `Rotate`), or that
/// none is known from. Before that entry a device may still seal under the old key. A
/// change's `head_pos` is signed by its author, so this counts only what devices have shown.
pub fn not_caught_up(
    chain: &Chain,
    me: DeviceId,
    answered_at: u64,
    latest_head: impl Fn(DeviceId) -> Option<u64>,
) -> usize {
    chain
        .current_devices()
        .filter(|(id, _)| *id != me)
        .filter(|(id, _)| latest_head(*id).is_none_or(|h| h < answered_at))
        .count()
}

/// The removal confirmation (§6, as Amendment A2.5 changes it): devices stop sending as
/// soon as they hear of the removal, through its mark or the chain.
pub fn confirmation(member: &str, not_caught_up: usize, steward_device: &str) -> String {
    let waiting = match not_caught_up {
        0 => "every device has".to_owned(),
        1 => "1 hasn't yet".to_owned(),
        n => format!("{n} haven't yet"),
    };
    format!(
        "{member} keeps everything they already have from this space. Devices stop sending \
         them changes as soon as they hear of this removal; {waiting}. The space is re-keyed \
         when {steward_device} confirms."
    )
}

#[cfg(test)]
mod tests;
