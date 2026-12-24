//! Following a takeover, and races with the old steward (ADR-0035 Amendment A1.2 step 5,
//! A1.4): the device's side of [`super::chain::StewardChain::take_over`].
//!
//! **A device follows a `Takeover` only through [`follow`]**, when all of these hold:
//! - the chain accepts it at the claim's `based_on` + 1 (the standby that stands, its
//!   claim, 24 hours to 7 days after the claim's `signed_at`), or it wins a race there;
//! - it is signed no more than 5 minutes ahead of this device's clock;
//! - **24 hours have passed on this device's own clock since it first saw the claim**
//!   ([`super::standby::see`]): a device that first sees the claim and the `Takeover`
//!   together, after being offline, waits too, so a back-dated claim makes no device follow
//!   sooner;
//! - this device accepted no urgent removal against the standby's device or member whose
//!   `head` is at or before `based_on`. One accepted after following makes the `Takeover`
//!   lose here ([`unfollow`]).
//!
//! **A race** between an old-steward entry and a `Takeover` at one position is settled by
//! [`super::chain::Chain::settle_race`]'s table, from signed data only, so every device ends
//! on the same branch. **The losing branch is void, but its cutoffs stand**
//! ([`keep_voided`], [`held`]): a `RemoveMember`, `RemoveDevice`, or `SetRole` to a lower
//! role from it holds its target, as a standing urgent removal does, until the winning
//! steward writes the same cutoff or a `DismissRemoval` names the voided entry. A voided
//! cutoff aimed at the winning steward's member or device is dropped. Everything else in the
//! losing branch is undone; a change made on it is judged at the last entry the branches
//! share ([`super::chain::Chain::voided_base`]). The voided branch's keys come back from
//! [`super::chain::keys_in`], for the caller to keep until it re-seals.

use super::chain::{Chain, Entry, Event, Race};
use super::removal::Target;
use super::standby::{self, SignedClaim};
use super::{MemberId, Role, SpaceId};
use crate::identity::DeviceId;
use crate::{Result, SyncError};
use std::collections::BTreeSet;

/// What [`follow`] did with a `Takeover`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Followed {
    /// The chain holds it now. `voided` is the old steward's branch it beat, if any.
    Now { voided: Vec<Entry> },
    /// The old steward's entry at that position wins; nothing changed.
    Lost,
    /// Not before this time on this device's clock: the caller holds it, and changes made on
    /// it, until then, and shows [`following_notice`].
    At(i64),
    /// This device accepted an urgent removal against the standby: it never follows.
    Never,
}

fn takeover_of(entry: &Entry) -> Result<super::chain::Takeover> {
    match entry.event()? {
        Event::Takeover(t) => Ok(t),
        _ => Err(SyncError::Protocol("not a takeover")),
    }
}

fn claim_of(t: &super::chain::Takeover) -> Result<SignedClaim> {
    let bad = || SyncError::Protocol("bad claim in a takeover");
    Ok(SignedClaim {
        bytes: crate::b64::decode(&t.claim.bytes).ok_or_else(bad)?,
        signature: crate::b64::decode_array::<64>(&t.claim.signature).ok_or_else(bad)?,
    })
}

/// Follows a `Takeover` (`entry`) if this device may now; see the module's docs. It records
/// the claim's first sight here if this is the first time, so the wait starts now.
pub fn follow(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    entry: Entry,
    now_ms: i64,
) -> Result<Followed> {
    let t = takeover_of(&entry)?;
    let n = usize::try_from(entry.position()?)
        .map_err(|_| SyncError::Protocol("bad chain position"))?;
    let held = chain.entries().len();
    if n > held {
        return Err(SyncError::Protocol(
            "a takeover past this device's head: fetch the chain first",
        ));
    }
    if n < held && chain.entries()[n] == entry {
        return Ok(Followed::Now { voided: Vec::new() });
    }
    // Checked in full before anything is kept: at the head, or as a race.
    if n == held {
        chain.clone().append_entry(entry.clone(), true)?;
    } else {
        match chain.clone().append_entry(entry.clone(), true) {
            Err(SyncError::StewardRace) => {}
            Err(e) => return Err(e),
            Ok(()) => return Err(SyncError::Protocol("not a race")),
        }
    }
    let signed = claim_of(&t)?;
    let claim = standby::read(&signed.bytes)?;
    if entry.signed_at()? > now_ms.saturating_add(standby::AHEAD_MS) {
        return Ok(Followed::At(entry.signed_at()? - standby::AHEAD_MS));
    }
    let standby_id = claim.signer;
    if super::marks::against(conn, chain, standby_id, claim.based_on.1)? {
        return Ok(Followed::Never);
    }
    let first = standby::see(conn, chain, &signed, &claim, now_ms)?;
    let at = first.saturating_add(standby::WAIT_MS);
    if now_ms < at {
        return Ok(Followed::At(at));
    }
    if n == held {
        chain.append_entry(entry, true)?;
        return Ok(Followed::Now { voided: Vec::new() });
    }
    match chain.race(entry)? {
        Race::Kept => Ok(Followed::Lost),
        Race::Won { voided, base } => {
            keep_voided(conn, chain, &voided, base)?;
            Ok(Followed::Now { voided })
        }
    }
}

/// An old-steward entry at a position where this device holds a `Takeover`'s branch:
/// [`Chain::settle_race`], keeping the voided branch's cutoffs if the entry wins.
pub fn settle_race(conn: &rusqlite::Connection, chain: &mut Chain, entry: Entry) -> Result<Race> {
    let race = chain.settle_race(entry)?;
    if let Race::Won { voided, base } = &race {
        keep_voided(conn, chain, voided, *base)?;
    }
    Ok(race)
}

/// After this device accepts an urgent removal: a `Takeover` it followed whose standby that
/// removal names, with a `head` at or before the `Takeover`'s `based_on`, loses here after
/// all (A1.2 step 5). The chain goes back to `based_on`; returns the voided entries.
pub fn unfollow(conn: &rusqlite::Connection, chain: &mut Chain) -> Result<Option<Vec<Entry>>> {
    for (n, entry) in chain.entries().iter().enumerate() {
        let Ok(Event::Takeover(t)) = entry.event() else {
            continue;
        };
        let standby_id = crate::identity::DeviceId::from_hex(&t.new_steward)
            .ok_or(SyncError::Protocol("bad device id"))?;
        let base = n as u64 - 1;
        if super::marks::against(conn, chain, standby_id, base)? {
            let voided = chain.void_from(n)?;
            keep_voided(conn, chain, &voided, base)?;
            return Ok(Some(voided));
        }
    }
    Ok(None)
}

pub(crate) const MIGRATION: &str = "
-- Entries of branches this device voided (ADR-0035 Amendment A1.4), with the position of the
-- last entry the branches share. A cutoff among them names its target and, for a role
-- change, the lower role: it holds the target until the winning chain writes the same
-- cutoff or dismisses it.
CREATE TABLE sync_space_voided (
    space  BLOB    NOT NULL CHECK (length(space) = 16),
    entry  BLOB    NOT NULL CHECK (length(entry) = 32),
    base   INTEGER NOT NULL,
    member BLOB    CHECK (length(member) = 16),
    device BLOB    CHECK (length(device) = 16),
    role   TEXT,
    PRIMARY KEY (space, entry),
    CHECK (member IS NULL OR device IS NULL)
) WITHOUT ROWID;
";

/// Keeps a voided branch (`voided`, sharing `chain` up to `base`): every entry's hash, and
/// for each cutoff its target. Notes them in `chain` too.
pub fn keep_voided(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    voided: &[Entry],
    base: u64,
) -> Result<()> {
    let bad = || SyncError::Protocol("a bad id in a voided entry");
    for entry in voided {
        let (member, device, role) = match entry.event()? {
            Event::RemoveMember(r) => (
                Some(MemberId::from_hex(&r.member).ok_or_else(bad)?),
                None,
                None,
            ),
            Event::RemoveDevice(r) => (
                None,
                Some(DeviceId::from_hex(&r.device).ok_or_else(bad)?),
                None,
            ),
            Event::SetRole(s) => {
                let m = MemberId::from_hex(&s.member).ok_or_else(bad)?;
                let lower = chain.role_at(m, base).is_some_and(|before| s.role < before);
                if lower {
                    (Some(m), None, Some(s.role))
                } else {
                    (None, None, None)
                }
            }
            _ => (None, None, None),
        };
        conn.execute(
            "INSERT INTO sync_space_voided (space, entry, base, member, device, role)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING",
            rusqlite::params![
                chain.space().0.as_slice(),
                entry.hash().as_slice(),
                i64::try_from(base).map_err(|_| SyncError::Protocol("bad position"))?,
                member.map(|m| m.0.to_vec()),
                device.map(|d| d.0.to_vec()),
                role.map(super::marks::role_text)
            ],
        )?;
        chain.note_voided(entry.hash(), base);
    }
    Ok(())
}

/// Notes in a loaded chain the voided entries this device kept ([`keep_voided`]).
pub fn load(conn: &rusqlite::Connection, chain: &mut Chain) -> Result<()> {
    let space: SpaceId = chain.space();
    let mut stmt = conn.prepare("SELECT entry, base FROM sync_space_voided WHERE space = ?1")?;
    let rows = stmt
        .query_map([space.0.as_slice()], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (hash, base) in rows {
        let damaged = || SyncError::Protocol("a damaged voided entry");
        chain.note_voided(
            hash.try_into().map_err(|_| damaged())?,
            u64::try_from(base).map_err(|_| damaged())?,
        );
    }
    Ok(())
}

/// The current devices that voided cutoffs still hold: each until the winning chain writes
/// the same cutoff (the target removed, or its member's role at or below the voided one) or a
/// `DismissRemoval` by a steward that isn't the target names the voided entry. A cutoff aimed
/// at the steward's own member or device is dropped.
pub fn held(conn: &rusqlite::Connection, chain: &Chain) -> Result<BTreeSet<DeviceId>> {
    let space = chain.space();
    let mut stmt = conn.prepare(
        "SELECT entry, member, device, role FROM sync_space_voided
         WHERE space = ?1 AND (member IS NOT NULL OR device IS NOT NULL)",
    )?;
    let rows = stmt
        .query_map([space.0.as_slice()], |r| {
            Ok((
                r.get::<_, Vec<u8>>(0)?,
                r.get::<_, Option<Vec<u8>>>(1)?,
                r.get::<_, Option<Vec<u8>>>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let damaged = || SyncError::Protocol("a damaged voided entry");
    let steward_member = chain.device(chain.steward()).map(|d| d.member);
    let mut out = BTreeSet::new();
    for (hash, member, device, role) in rows {
        let hash: [u8; 32] = hash.try_into().map_err(|_| damaged())?;
        let role: Option<Role> = role.as_deref().map(super::marks::parse_role).transpose()?;
        let target = match (member, device) {
            (Some(m), None) => Target::Member(MemberId(m.try_into().map_err(|_| damaged())?)),
            (None, Some(d)) => Target::Device(DeviceId(d.try_into().map_err(|_| damaged())?)),
            _ => return Err(damaged()),
        };
        let written = match (target, role) {
            (Target::Member(m), Some(r)) => {
                chain.member(m).is_none_or(|x| x.removed || x.role <= r)
            }
            _ => target.gone(chain),
        };
        if written || target.dismissed(chain, &hash) || target.member(chain) == steward_member {
            continue;
        }
        out.extend(target.devices(chain)?);
    }
    Ok(out)
}

/// What a device shows while it waits to follow a takeover.
pub fn following_notice(backup: &str, at: &str) -> String {
    format!("{backup} took over as steward. This device follows at {at}.")
}

/// What a returning steward whose entries lost sees.
pub fn lost_notice(backup: &str, at: &str) -> String {
    format!(
        "{backup} took over as steward at {at}. Changes this device made to membership after \
         that were not kept."
    )
}

/// The space's one message for a race.
pub fn race_notice(backup: &str, steward_device: &str, winner: &str, undone: usize) -> String {
    let undone = match undone {
        1 => "1 change was undone".to_owned(),
        n => format!("{n} changes were undone"),
    };
    format!(
        "{backup} and {steward_device} both acted as steward. {winner} stays steward. \
         {undone}; removals were kept."
    )
}

#[cfg(test)]
mod tests;
