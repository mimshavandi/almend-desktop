//! Removing a member or one of its devices, and leaving (ADR-0035 §6).
//!
//! 1. **The device that asks** signs a removal request ([`ask`]) and, at once, stops
//!    delivering to the removed devices and holds their new changes: it keeps them as
//!    **pending removals** in its own table until the chain settles them ([`settle`]) or the
//!    steward refuses the request ([`drop_refused`]). Holding never refuses: once the chain
//!    has the removal, its cutoff decides which held changes count (§8).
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
use super::request::{Ask, Checked, SignedRequest, sign};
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
    fn ask(self) -> Ask {
        match self {
            Target::Member(m) => Ask::RemoveMember { member: m.to_hex() },
            Target::Device(d) => Ask::RemoveDevice { device: d.to_hex() },
        }
    }

    /// The current devices it removes.
    fn devices(self, chain: &Chain) -> Result<Vec<DeviceId>> {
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
-- Removals this device asked for that the chain hasn't settled yet (ADR-0035 §6): it
-- delivers nothing to these devices and holds their new changes meanwhile.
CREATE TABLE sync_space_pending_removals (
    space    BLOB    NOT NULL CHECK (length(space) = 16),
    device   BLOB    NOT NULL CHECK (length(device) = 16),
    request  BLOB    NOT NULL CHECK (length(request) = 32),
    asked_at INTEGER NOT NULL,
    PRIMARY KEY (space, device)
) WITHOUT ROWID;
";

/// Asks for a removal as `me`: signs the request and records its devices as pending
/// removals, in one transaction. It replaces nothing: once a removal of a target is applied,
/// the target is gone. The caller sends
/// the request to the steward's request mailbox, and resends until it is answered or
/// refused.
pub fn ask(
    conn: &rusqlite::Connection,
    chain: &Chain,
    me: &DeviceKeys,
    target: Target,
    now_ms: i64,
    expires_at: i64,
) -> Result<SignedRequest> {
    let devices = target.devices(chain)?;
    let request = sign(me, &chain.space(), target.ask(), None, now_ms, expires_at)?;
    let hash = request.hash();
    let sp = dn_store::savepoint(conn, "sync_space_ask_removal")?;
    let recorded = devices.iter().try_for_each(|d| {
        conn.execute(
            "INSERT INTO sync_space_pending_removals (space, device, request, asked_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (space, device) DO UPDATE SET request = ?3, asked_at = ?4",
            rusqlite::params![
                chain.space().0.as_slice(),
                d.0.as_slice(),
                hash.as_slice(),
                now_ms
            ],
        )
        .map(|_| ())
    });
    match recorded {
        Ok(()) => sp.release()?,
        Err(e) => {
            if let Err(re) = sp.rollback() {
                eprintln!("space removal: rolling back failed: {re}");
            }
            return Err(e.into());
        }
    }
    Ok(request)
}

/// The devices this device has asked to remove that the chain hasn't removed yet.
pub fn pending(conn: &rusqlite::Connection, space: &SpaceId) -> Result<BTreeSet<DeviceId>> {
    let mut stmt =
        conn.prepare("SELECT device FROM sync_space_pending_removals WHERE space = ?1")?;
    let rows = stmt.query_map([space.0.as_slice()], |r| r.get::<_, Vec<u8>>(0))?;
    let mut out = BTreeSet::new();
    for row in rows {
        let bytes: [u8; 16] = row?
            .try_into()
            .map_err(|_| SyncError::Protocol("a damaged pending removal"))?;
        out.insert(DeviceId(bytes));
    }
    Ok(out)
}

/// Forgets the pending removals the chain has carried out. Returns how many.
pub fn settle(conn: &rusqlite::Connection, chain: &Chain) -> Result<usize> {
    let mut n = 0;
    for device in pending(conn, &chain.space())? {
        if chain.device(device).is_some_and(|d| d.removed.is_some()) {
            n += conn.execute(
                "DELETE FROM sync_space_pending_removals WHERE space = ?1 AND device = ?2",
                rusqlite::params![chain.space().0.as_slice(), device.0.as_slice()],
            )?;
        }
    }
    Ok(n)
}

/// Forgets the pending removals of a request the steward refused (its signed refusal names
/// `request`, [`super::request::read_refusal`]): delivery to those devices resumes, and their
/// held changes are judged as usual.
pub fn drop_refused(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    request: &[u8; 32],
) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM sync_space_pending_removals WHERE space = ?1 AND request = ?2",
        rusqlite::params![space.0.as_slice(), request.as_slice()],
    )?)
}

/// Whether to hold a change from `author` rather than judge it: a removal this device asked
/// for names it and the chain hasn't carried it out yet.
pub fn holds(pending: &BTreeSet<DeviceId>, chain: &Chain, author: DeviceId) -> bool {
    pending.contains(&author) && chain.device(author).is_some_and(|d| d.removed.is_none())
}

/// Whom `me` delivers to, and where: the chain's current devices, less `me` and the
/// devices in `pending`. The one answer fan-out, forwarding and serving use.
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

/// Whom `me`'s sync mailbox grants delivery to: every other current device.
pub fn sync_grantees(chain: &Chain, me: DeviceId) -> Vec<PublicIdentity> {
    chain
        .current_devices()
        .filter(|(id, _)| *id != me)
        .map(|(_, d)| d.keys)
        .collect()
}

/// The steward's answer to a removal request that passed [`super::request::check`]:
/// `RemoveMember` or `RemoveDevice` with the last `seq` it accepted from each removed device
/// (`last_seq`, from its own vector), `Rotate`, and, once a request mailbox exists, the new
/// one (`new_mailbox`, made by the caller). All of them, or none.
pub fn answer(
    sc: &mut StewardChain,
    steward: &DeviceKeys,
    checked: &Checked,
    last_seq: impl Fn(DeviceId) -> u64,
    new_mailbox: Option<Mailbox>,
) -> Result<Vec<super::chain::Entry>> {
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
    let devices = target.devices(sc.chain())?;
    let mut entries = match target {
        Target::Member(m) => {
            let cutoffs: Vec<_> = devices.iter().map(|d| (*d, last_seq(*d))).collect();
            sc.remove_member(steward, m, by, &cutoffs, answers)?
        }
        Target::Device(d) => sc.remove_device(steward, d, by, last_seq(d), answers)?,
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
    Ok(entries)
}

/// What the entries after position `since` changed for a remaining device: whom they
/// removed, and whether the key was rotated. A device that sees removals stops delivering to
/// them, seals with [`Chain::epoch`]'s key, and rotates its sync mailbox for
/// [`sync_grantees`] (dn-sync §10.2).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Applied {
    pub removed: BTreeSet<DeviceId>,
    pub rotated: bool,
}

impl Applied {
    /// Whether this device's sync mailbox must be rotated.
    pub fn rotate_mailbox(&self) -> bool {
        !self.removed.is_empty()
    }
}

/// [`Applied`] for the entries after `since`; `epoch_then` is the epoch this device sealed
/// with before them.
pub fn applied_since(chain: &Chain, since: u64, epoch_then: u32) -> Applied {
    // A removal is a cutoff that leaves no role.
    let removed = chain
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
        removed,
        rotated: chain.epoch() != epoch_then,
    }
}

/// How many remaining devices other than `me` haven't caught up with the removal at chain
/// position `removal_pos`: whose latest change known here names an earlier `head_pos`
/// (`latest_head`), or that none is known from. A change's `head_pos` is signed by its
/// author, so this counts only what devices have shown.
pub fn not_caught_up(
    chain: &Chain,
    me: DeviceId,
    removal_pos: u64,
    latest_head: impl Fn(DeviceId) -> Option<u64>,
) -> usize {
    chain
        .current_devices()
        .filter(|(id, _)| *id != me)
        .filter(|(id, _)| latest_head(*id).is_none_or(|h| h < removal_pos))
        .count()
}

/// The removal confirmation (§6).
pub fn confirmation(member: &str, not_caught_up: usize) -> String {
    let waiting = match not_caught_up {
        1 => "1 device hasn't caught up yet.".to_owned(),
        n => format!("{n} devices haven't caught up yet."),
    };
    format!(
        "{member} keeps everything they already have from this space. They won't get changes \
         made after every member's device has caught up. {waiting}"
    )
}

#[cfg(test)]
mod tests;
