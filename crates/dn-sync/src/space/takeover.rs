//! Following a takeover, and races with the old steward (ADR-0035 Amendment A1.2 step 6,
//! A1.4): the device's side of [`super::chain::StewardChain::take_over`].
//!
//! **A device follows a `Takeover` only through [`follow`]**, when all of these hold:
//! - the chain accepts it at the claim's `based_on` + 1 (the standby that stands, its claim
//!   and, where the chain needs one, a third owner's co-signature, 24 hours to 7 days after
//!   the claim's `signed_at`), or it wins a race there;
//! - it is signed no more than 5 minutes ahead of this device's clock;
//! - **the claim passed A1.2 step 4's check when this device first saw it**
//!   ([`super::standby::check`]), on its own clock, against the chain as the claim found it
//!   (the entries up to `based_on`): from the standby that stood there, co-signed where
//!   needed, at most 7 days old, on a request that still held. A device that first sees the
//!   claim and the `Takeover` together runs that check then, so a claim too old to accept is
//!   refused, however its `Takeover` is dated;
//! - **24 hours have passed on this device's own clock since it first saw the claim**
//!   ([`super::standby::see`]), so a back-dated claim makes no device follow sooner.
//!
//! Urgent removals don't stop a `Takeover`: an owner who objects refuses to co-sign, which
//! every device judges alike.
//!
//! **A race** between an old-steward entry and a `Takeover` at one position is settled by
//! the table in A1.4 ([`settle_race`]). A co-signed `Takeover` is decided from signed data
//! alone, so a device that was offline for the whole window decides as the others: with
//! reason `lost` it beats every old-steward entry, and the voided branch's cutoffs aren't
//! kept; with `offline`, only an entry against the standby beats it. Without a co-signature,
//! `T` counts as signed no earlier than this device first saw its claim, plus 24 hours, less
//! 5 minutes ([`t_time`]); with reason `lost`, only an entry against the standby beats it;
//! and an old-steward entry that comes more than 48 hours after first sight is held
//! ([`hold_until`]). **The race closes** [`RACE_WINDOW_MS`] after this device followed, and
//! without a co-signature no later than [`HOLD_AFTER_MS`] after first sight: an old-steward
//! entry at that position after that is refused.
//!
//! **A claim past its end** (7 days, plus 24 hours) voids nothing: a device that holds
//! entries after its `based_on` refuses its `Takeover`, co-signed or not. Only a device still
//! at `based_on` in a co-signed space follows such a `Takeover`, up to
//! [`standby::MAX_LATE_MS`] after the co-signature ([`standby::check_with_takeover`]).
//!
//! **What callers must do.** A device runs [`standby::check`] and [`standby::see`] when a
//! claim arrives, not only when its `Takeover` does: first sight starts the wait, and
//! [`hold_until`] needs it. Every check here runs before any replay of the chain, and the
//! old steward's key can sign any number of entries, so a caller rate-limits the peers whose
//! rival branches ([`keep_losing_branch`]) or races fail. No caller in this crate does yet
//! (#1540).
//!
//! **The losing branch is void, but its cutoffs stand** ([`keep_voided`], [`held`]): a
//! `RemoveMember`, `RemoveDevice`, or `SetRole` to a lower role from it holds its target, as
//! a standing urgent removal does, until the winning steward writes the same cutoff or a
//! `DismissRemoval` names the voided entry. A voided cutoff aimed at the winning steward's
//! member or device is dropped. Everything else in the losing branch is undone; a change made
//! on it is judged at the last entry the branches share
//! ([`super::chain::Chain::voided_base`]). The voided branch's keys come back from
//! [`super::chain::keys_in`], for the caller to keep until it re-seals.

use super::chain::{Chain, Entry, Event, Race};
use super::removal::Target;
use super::standby::{self, SignedClaim, SignedCosign};
use super::{MemberId, Role, SpaceId};
use crate::identity::DeviceId;
use crate::{Result, SyncError};
use std::collections::BTreeSet;

/// How long after following a `Takeover`, on this device's clock, an old-steward entry at
/// its position can still race it (A1.4).
pub const RACE_WINDOW_MS: i64 = standby::WAIT_MS;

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
    /// The claim failed A1.2 step 4's check at this device's first sight: it never follows.
    Refused(standby::Refused),
}

fn is_takeover(entry: &Entry) -> bool {
    matches!(entry.event(), Ok(Event::Takeover(_)))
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

fn cosign_of(t: &super::chain::Takeover) -> Result<Option<SignedCosign>> {
    let bad = || SyncError::Protocol("bad co-signature in a takeover");
    t.cosign
        .as_ref()
        .map(|m| {
            Ok(SignedCosign {
                bytes: crate::b64::decode(&m.bytes).ok_or_else(bad)?,
                signature: crate::b64::decode_array::<64>(&m.signature).ok_or_else(bad)?,
            })
        })
        .transpose()
}

/// When a `Takeover` with no co-signature counts as signed in a race on this device (A1.4):
/// no earlier than this device's first sight of its claim (`first_seen`) plus 24 hours, less
/// 5 minutes, since this device could follow it no sooner. A co-signed one is decided
/// without it.
pub fn t_time(t: &Entry, first_seen: i64) -> Result<i64> {
    Ok(t.signed_at()?
        .max(first_seen.saturating_add(standby::WAIT_MS - standby::AHEAD_MS)))
}

/// Whether a third owner agreed that the old steward's key is lost: then nothing it signs at
/// the `Takeover`'s place counts, its cutoffs included (A1.4).
fn lost_and_cosigned(t: &Entry) -> Result<bool> {
    let tk = takeover_of(t)?;
    Ok(
        tk.cosign.is_some()
            && standby::read(&claim_of(&tk)?.bytes)?.reason == standby::Reason::Lost,
    )
}

/// Without a co-signature, an old-steward entry at a seen claim's `based_on` + 1 that comes
/// more than [`HOLD_AFTER_MS`] after this device first saw the claim is held, not applied,
/// until the claim can no longer be taken over: the time this returns (A1.4). A `Takeover`
/// that comes meanwhile follows as usual, and the held entry then comes too late to race it.
/// `None`: apply it now.
pub fn hold_until(
    conn: &rusqlite::Connection,
    chain: &Chain,
    entry: &Entry,
    now_ms: i64,
) -> Result<Option<i64>> {
    let at_head = usize::try_from(entry.position()?).ok() == Some(chain.entries().len());
    if !at_head || matches!(entry.event()?, Event::Takeover(_)) || standby::needs_cosign(chain) {
        return Ok(None);
    }
    let mut until = None;
    let mut stmt = conn
        .prepare("SELECT signed_at, first_seen, bytes FROM sync_space_claims WHERE space = ?1")?;
    let seen = stmt
        .query_map([chain.space().0.as_slice()], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (signed_at, first_seen, bytes) in seen {
        let claim = standby::read(&bytes)?;
        let late = now_ms > first_seen.saturating_add(HOLD_AFTER_MS);
        if late && claim.based_on == (chain.head(), chain.head_pos()) {
            let end = signed_at
                .saturating_add(standby::MAX_AGE_MS)
                .saturating_add(standby::WAIT_MS);
            if now_ms <= end {
                until = until.max(Some(end));
            }
        }
    }
    Ok(until)
}

/// When a claim can no longer be taken over on a device that holds entries after its
/// `based_on`: 7 days after it, and the 24 hours after that. An old-steward entry
/// [`hold_until`] held is applied then, so a `Takeover` racing it after that is refused,
/// co-signed or not.
fn claim_end(claimed_at: i64) -> i64 {
    claimed_at.saturating_add(standby::MAX_AGE_MS + standby::WAIT_MS)
}

/// How long after first sight of a claim, with no co-signature, this device takes an
/// old-steward entry at its place as a stop or a race: its own wait, then the race window.
pub const HOLD_AFTER_MS: i64 = standby::WAIT_MS + RACE_WINDOW_MS;

/// Follows a `Takeover` (`entry`) if this device may now; see the module's docs. At the
/// claim's first sight here it checks the claim and records it, so the wait starts now. When
/// it follows, it records when ([`RACE_WINDOW_MS`]); if it wins a race, the voided branch is
/// kept ([`keep_voided`]) in the same transaction, before the chain changes.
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
    // Cheap checks first: the signer. Only then a copy of the chain.
    chain.check_signer(&entry)?;
    // Checked in full before anything is kept or promised: at the head, or as a race.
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
    let claimed_at = standby::read(&signed.bytes)?.signed_at;
    if claimed_at > now_ms.saturating_add(standby::AHEAD_MS) {
        return Ok(Followed::Refused(standby::Refused::FromTheFuture));
    }
    if entry.signed_at()? > now_ms.saturating_add(standby::AHEAD_MS) {
        return Ok(Followed::At(entry.signed_at()? - standby::AHEAD_MS));
    }
    // On a device that holds entries after `based_on`, a claim past its end voids nothing,
    // co-signed or not: the `Takeover`'s own date is the standby's to choose.
    if n < held && now_ms > claim_end(claimed_at) {
        return Ok(Followed::Refused(standby::Refused::Expired));
    }
    // The chain as the claim found it: what came after `based_on`, on either branch, has no
    // say in whether the claim stood.
    let base = chain.prefix(n)?;
    let first = match standby::first_seen(conn, &base.space(), &signed.hash())? {
        Some(first) => first,
        None => {
            match standby::check_with_takeover(
                &base,
                &signed,
                cosign_of(&t)?.as_ref(),
                now_ms,
                n == held,
            )? {
                Ok(checked) => standby::see(conn, &base, &checked, now_ms)?,
                Err(why) => return Ok(Followed::Refused(why)),
            }
        }
    };
    let at = first.saturating_add(standby::WAIT_MS);
    if now_ms < at {
        return Ok(Followed::At(at));
    }
    let followed = (n as u64, first, now_ms);
    let mut next = chain.clone();
    if n == held {
        next.append_entry(entry, true)?;
        let sp = dn_store::savepoint(conn, "sync_space_follow")?;
        record_followed(conn, &next.space(), followed)?;
        super::save(conn, &next)?;
        sp.release()?;
        *chain = next;
        return Ok(Followed::Now { voided: Vec::new() });
    }
    match next.race(entry.clone(), t_time(&entry, first)?)? {
        Race::Kept => Ok(Followed::Lost),
        Race::Won { voided, base } => {
            let lost = Voided {
                entries: &voided,
                base,
                cutoffs: !lost_and_cosigned(&entry)?,
            };
            keep_then_swap(conn, chain, next, lost, now_ms, Some(followed))?;
            Ok(Followed::Now { voided })
        }
    }
}

/// The standby that wrote a `Takeover` itself ([`super::chain::StewardChain::take_over`])
/// records it as followed now, so its race closes as every other device's does. Its
/// `Takeover` counts as signed at its own `signed_at` ([`t_time`]): no wait of its own came
/// after.
pub fn took_over(conn: &rusqlite::Connection, chain: &Chain, now_ms: i64) -> Result<()> {
    let head = chain
        .entries()
        .last()
        .filter(|e| matches!(e.event(), Ok(Event::Takeover(_))))
        .ok_or(SyncError::Protocol("the chain's head isn't a takeover"))?;
    // A first sight that makes `t_time` its `signed_at`.
    let first_seen = head
        .signed_at()?
        .saturating_sub(standby::WAIT_MS - standby::AHEAD_MS);
    record_followed(conn, &chain.space(), (chain.head_pos(), first_seen, now_ms))
}

/// Records that this device followed the `Takeover` at `pos`, having first seen its claim at
/// `first_seen`, at `followed_at` on its own clock, in place of any earlier record there: a
/// later `Takeover` at a place an old-steward entry won has a race of its own.
fn record_followed(
    conn: &rusqlite::Connection,
    space: &SpaceId,
    (pos, first_seen, followed_at): (u64, i64, i64),
) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_space_followed (space, pos, first_seen, followed_at)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (space, pos) DO UPDATE
         SET first_seen = excluded.first_seen, followed_at = excluded.followed_at",
        rusqlite::params![
            space.0.as_slice(),
            i64::try_from(pos).map_err(|_| SyncError::Protocol("bad position"))?,
            first_seen,
            followed_at
        ],
    )?;
    Ok(())
}

/// When this device first saw the claim of the `Takeover` it followed at `pos`, and when it
/// followed it.
fn followed_at(conn: &rusqlite::Connection, space: &SpaceId, pos: u64) -> Result<(i64, i64)> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT first_seen, followed_at FROM sync_space_followed WHERE space = ?1 AND pos = ?2",
        rusqlite::params![
            space.0.as_slice(),
            i64::try_from(pos).map_err(|_| SyncError::Protocol("bad position"))?
        ],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()?
    .ok_or(SyncError::Protocol(
        "no record of when this device followed that takeover",
    ))
}

/// A branch that lost here: its entries, from the race's position on, the position of the
/// last entry the branches share, and whether its cutoffs stand ([`keep_voided`]).
struct Voided<'a> {
    entries: &'a [Entry],
    base: u64,
    cutoffs: bool,
}

/// Keeps the voided branch, records the `Takeover` followed if one was (`followed`), and
/// stores `next` in place of the stored chain after the branch's `base`, in one
/// transaction, then moves `chain` to `next`: if storing fails, all of it is left as it
/// was.
fn keep_then_swap(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    mut next: Chain,
    lost: Voided,
    now_ms: i64,
    followed: Option<(u64, i64, i64)>,
) -> Result<()> {
    // A savepoint, so this works inside a caller's transaction; dropped, it rolls back.
    let sp = dn_store::savepoint(conn, "sync_space_swap")?;
    keep_voided(
        conn,
        &mut next,
        lost.entries,
        lost.base,
        lost.cutoffs,
        now_ms,
    )?;
    if let Some(f) = followed {
        record_followed(conn, &next.space(), f)?;
    }
    super::replace_after(conn, &next, lost.base)?;
    sp.release()?;
    *chain = next;
    Ok(())
}

/// The held `Takeover` at the position of `entry`, an old-steward entry racing it, with when
/// it counts as signed here ([`t_time`]). Refused once the race closed on this device:
/// [`RACE_WINDOW_MS`] after it followed.
fn open_race(
    conn: &rusqlite::Connection,
    chain: &Chain,
    entry: &Entry,
    now_ms: i64,
) -> Result<i64> {
    let n = entry.position()?;
    let held = usize::try_from(n)
        .ok()
        .and_then(|i| chain.entries().get(i))
        .filter(|e| matches!(e.event(), Ok(Event::Takeover(_))))
        .ok_or(SyncError::Protocol("no takeover held at that place"))?;
    let (first, followed) = followed_at(conn, &chain.space(), n)?;
    // With no co-signature, the race also closes when an entry held back would have been
    // (`hold_until`).
    let mut closes = followed.saturating_add(RACE_WINDOW_MS);
    if takeover_of(held)?.cosign.is_none() {
        closes = closes.min(first.saturating_add(HOLD_AFTER_MS));
    }
    if now_ms > closes {
        return Err(SyncError::Protocol(
            "the old steward signed this after the takeover had settled here: not kept",
        ));
    }
    t_time(held, first)
}

/// An old-steward entry at a position where this device holds a `Takeover`'s branch, while
/// the race is open ([`RACE_WINDOW_MS`]): A1.4's table, keeping the voided branch's cutoffs
/// if the entry wins.
pub fn settle_race(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    entry: Entry,
    now_ms: i64,
) -> Result<Race> {
    let t_time = open_race(conn, chain, &entry, now_ms)?;
    let mut next = chain.clone();
    let race = next.settle_race(entry, t_time)?;
    if let Race::Won { voided, base } = &race {
        let lost = Voided {
            entries: voided,
            base: *base,
            cutoffs: true,
        };
        keep_then_swap(conn, chain, next, lost, now_ms, None)?;
    }
    Ok(race)
}

/// The branch that lost a race here, as another device that held it sends it: `entries`
/// start at the race's position. A device that kept its own branch learns this way what the
/// other one cut off, so the voided cutoffs stand on every device (A1.4). The branch must
/// check out entry by entry and lose to the held entry at its position; a branch that would
/// win is refused, since a `Takeover` is followed only through [`follow`].
///
/// **Bounded,** since the old steward's key can sign any number of branches: one losing
/// branch is kept per race position, of at most [`MAX_LOSING_ENTRIES`] entries and
/// [`super::marks::MAX_PER_CHANGE`] cutoffs, as many as one change of urgent removals (A2).
/// An old-steward branch is kept only while the race is open here.
pub fn keep_losing_branch(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    entries: &[Entry],
    now_ms: i64,
) -> Result<()> {
    let first = entries.first().ok_or(SyncError::Protocol("no entries"))?;
    if entries.len() > MAX_LOSING_ENTRIES {
        return Err(SyncError::Protocol("a losing branch that long isn't kept"));
    }
    let cutoffs = entries
        .iter()
        .filter(|e| {
            matches!(
                e.event(),
                Ok(Event::RemoveMember(_) | Event::RemoveDevice(_) | Event::SetRole(_))
            )
        })
        .count();
    if cutoffs > super::marks::MAX_PER_CHANGE {
        return Err(SyncError::Protocol(
            "a losing branch with that many cutoffs isn't kept",
        ));
    }
    let n = usize::try_from(first.position()?)
        .map_err(|_| SyncError::Protocol("bad chain position"))?;
    if n == 0 || n >= chain.entries().len() {
        return Err(SyncError::Protocol("not a branch off this chain"));
    }
    // Cheap checks first: who signed the first entry, whether this device still keeps a
    // branch there, and when its race closes here. Only then a replay.
    chain.check_signer(first)?;
    // One slot per position and signer: at one position, a branch that starts with a
    // `Takeover` is signed by the standby that stood there, any other by the old steward.
    let kept: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_space_voided
                        WHERE space = ?1 AND base = ?2 AND takeover = ?3)",
        rusqlite::params![chain.space().0.as_slice(), n as i64 - 1, is_takeover(first)],
        |r| r.get(0),
    )?;
    if kept {
        return Err(SyncError::Protocol(
            "a voided branch at that place is kept already",
        ));
    }
    // When the branch's `Takeover` counts as signed, from this device's first sight of its
    // claim, or the held one's. Either race closes as A1.4 says: a `Takeover` branch 24 hours
    // after this device could have followed it.
    let t_time = match first.event()? {
        Event::Takeover(t) => {
            // A standby the winning branch removed or demoted plants no cutoffs.
            let standby = DeviceId::from_hex(&t.new_steward)
                .ok_or(SyncError::Protocol("a bad id in a takeover"))?;
            let stands = chain
                .device(standby)
                .filter(|d| d.removed.is_none())
                .and_then(|d| chain.member(d.member))
                .is_some_and(|m| !m.removed && m.role == Role::Owner);
            if !stands {
                return Err(SyncError::Protocol(
                    "a takeover by a standby this chain removed or demoted isn't kept",
                ));
            }
            let claimed_at = standby::read(&claim_of(&t)?.bytes)?.signed_at;
            if now_ms > claim_end(claimed_at) {
                return Err(SyncError::Protocol(
                    "that takeover came after its claim could be taken over: not kept",
                ));
            }
            let seen = standby::first_seen(conn, &chain.space(), &claim_of(&t)?.hash())?.ok_or(
                SyncError::Protocol(
                    "a takeover whose claim this device hasn't seen: follow it first",
                ),
            )?;
            let could_follow = seen.saturating_add(standby::WAIT_MS);
            if now_ms > could_follow.saturating_add(RACE_WINDOW_MS) {
                return Err(SyncError::Protocol(
                    "that takeover's race here has settled: not kept",
                ));
            }
            t_time(first, seen)?
        }
        _ => {
            let t_time = open_race(conn, chain, first, now_ms)?;
            if lost_and_cosigned(&chain.entries()[n])? {
                return Err(SyncError::Protocol(
                    "a branch of the key a third owner agreed was lost isn't kept",
                ));
            }
            t_time
        }
    };
    let mut branch = chain.prefix(n)?;
    for e in entries {
        branch.append_entry(e.clone(), true)?;
    }
    if chain.clone().race(first.clone(), t_time)? != Race::Kept {
        return Err(SyncError::Protocol(
            "that branch wins here: follow it instead",
        ));
    }
    let next = chain.clone();
    let lost = Voided {
        entries,
        base: n as u64 - 1,
        cutoffs: true,
    };
    keep_then_swap(conn, chain, next, lost, now_ms, None)
}

/// The most entries of one losing branch another device sends that this device keeps.
pub const MAX_LOSING_ENTRIES: usize = 64;

/// How long a voided entry that cuts nobody off is kept: long enough for changes made on it
/// to be re-sealed and judged (A1.4). A voided cutoff is kept until it ends as A1.4 says.
pub const VOIDED_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Forgets the voided entries of `space` that cut nobody off and were kept more than
/// [`VOIDED_TTL_MS`] ago. A change whose `head` names one of them is then judged as any
/// change on an unknown entry. The caller runs it with its other daily housekeeping.
pub fn prune(conn: &rusqlite::Connection, space: &SpaceId, now_ms: i64) -> Result<usize> {
    Ok(conn.execute(
        "DELETE FROM sync_space_voided
         WHERE space = ?1 AND member IS NULL AND device IS NULL AND kept_at < ?2",
        rusqlite::params![space.0.as_slice(), now_ms.saturating_sub(VOIDED_TTL_MS)],
    )?)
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
    -- Whether the branch starts with a `Takeover`: at one position, that tells its signer.
    takeover INTEGER NOT NULL CHECK (takeover IN (0, 1)),
    member BLOB    CHECK (length(member) = 16),
    device BLOB    CHECK (length(device) = 16),
    role   TEXT,
    -- When this device kept it, by its own clock.
    kept_at INTEGER NOT NULL,
    PRIMARY KEY (space, entry),
    CHECK (member IS NULL OR device IS NULL)
) WITHOUT ROWID;

-- The takeovers this device followed, by position, with when it first saw each claim and
-- when it followed, on its own clock: the race closes 24 hours after following (A1.4).
CREATE TABLE sync_space_followed (
    space       BLOB    NOT NULL CHECK (length(space) = 16),
    pos         INTEGER NOT NULL,
    first_seen  INTEGER NOT NULL,
    followed_at INTEGER NOT NULL,
    PRIMARY KEY (space, pos)
) WITHOUT ROWID;
";

/// Keeps a voided branch (`voided`, sharing `chain` up to `base`): every entry's hash, and
/// for each cutoff its target, with the time it was kept (`now_ms`). Notes them in `chain`
/// too.
pub fn keep_voided(
    conn: &rusqlite::Connection,
    chain: &mut Chain,
    voided: &[Entry],
    base: u64,
    cutoffs: bool,
    now_ms: i64,
) -> Result<()> {
    let bad = || SyncError::Protocol("a bad id in a voided entry");
    let takeover = voided.first().is_some_and(is_takeover);
    for entry in voided {
        let (member, device, role) = match entry.event()? {
            _ if !cutoffs => (None, None, None),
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
            "INSERT INTO sync_space_voided
             (space, entry, base, takeover, member, device, role, kept_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT DO NOTHING",
            rusqlite::params![
                chain.space().0.as_slice(),
                entry.hash().as_slice(),
                i64::try_from(base).map_err(|_| SyncError::Protocol("bad position"))?,
                takeover,
                member.map(|m| m.0.to_vec()),
                device.map(|d| d.0.to_vec()),
                role.map(super::marks::role_text),
                now_ms
            ],
        )?;
        chain.note_voided(entry.hash(), base);
    }
    Ok(())
}

/// Notes in a loaded chain the voided entries this device kept ([`keep_voided`]);
/// [`super::load`] calls it.
pub(crate) fn load(conn: &rusqlite::Connection, chain: &mut Chain) -> Result<()> {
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
