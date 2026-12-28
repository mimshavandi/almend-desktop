// SPDX-License-Identifier: Elastic-2.0
//! Judging a space change (ADR-0035 §7, §8). Every member device judges every change itself,
//! and **the verdict is a pure function of the change and the chain**, so every device that
//! holds the same chain reaches the same verdict.
//!
//! 1. **Check the author's signature** with its space identity from the chain. A change whose
//!    signature fails is an error, not a refusal: it isn't the author's, so it must not advance
//!    the author's vector. An author the chain doesn't know yet may be added in entries this
//!    device lacks, so its change is held, **unauthenticated** ([`Verdict::HoldUnknownAuthor`]):
//!    the caller keeps such holds under their own cap, never counted against a member.
//! 2. **Hold until the head is known.** A chain that doesn't reach `head_pos` holds the
//!    change ([`Verdict::Hold`]); the caller fetches the chain and judges again.
//! 3. **The head must be this device's entry at `head_pos`.** If it isn't
//!    ([`Verdict::HeadMismatch`]), the caller asks the author for the entry it claims and
//!    gives the answer to [`backing`]: a steward-signed entry at that place is a fork; an
//!    entry with that hash the steward didn't sign refuses the change; no answer, or anything
//!    else, leaves it waiting.
//! 4. **The author's role is its role at `head`.** A later cutoff (a `SetRole`, a
//!    `RemoveDevice` or a `RemoveMember`) whose `last_seq` is below the change's `seq` lowers
//!    it, or takes it away. A later entry never raises it.
//! 5. **Each operation is checked against that role** (§7). One operation the role doesn't
//!    allow refuses the whole change.
//!
//! **A refused change still counts as applied, with no effect** ([`Verdict::Refuse`]): it
//! advances its author's vector, so its later changes don't stall.
//!
//! **Verdicts move one way.** `head` is fixed in the change and later entries only lower the
//! role, so a verdict can go from accepted to refused, never back. After new chain entries a
//! device judges again the applied changes of each device in [`Chain::cut_after`]; one now
//! refused is undone (from the checkpoint after the cutoff, which comes with checkpoints).
//!
//! **What each role may do** (§7), by operation:
//!
//! | Operation | Least role |
//! |---|---|
//! | `put` `sync_vector`, id = the author's device id | viewer |
//! | `append` `comment`, id = `<author's member id>/<anything>` | commenter |
//! | `put` `comment` `{removed: true}` on its own comment | commenter |
//! | `put` `project_file`, `artifact`, `definition` (edits, trash, restore) | editor |
//! | `append` `artifact_version`, `definition_version` | editor |
//! | `put` `project`, `space_setting` | owner |
//! | `put` `comment` `{removed: true}` on anyone's comment | owner |
//! | `purge` of any record but a sync vector | owner |
//!
//! Anything else is refused whatever the role, and the refusal is final: a new collection
//! needs a new space change version, which older devices hold rather than refuse. A comment's
//! id names its author's member, so "its own comment" is decided from the change alone.
//!
//! Two different changes under one (author, seq) are the inbox's to catch (dn-sync §9.3), not
//! the verdict's.

use super::change::Opened;
use super::{Chain, Entry, MemberId, Role};
use dn_sync::change::Op;
use dn_sync::identity::DeviceId;
use dn_sync::{Result, SyncError};

const SYNC_VECTOR: &str = "sync_vector";
const COMMENT: &str = "comment";
const EDITOR_FIELDS: &[&str] = &["project_file", "artifact", "definition"];
const EDITOR_APPEND: &[&str] = &["artifact_version", "definition_version"];
const OWNER_FIELDS: &[&str] = &["project", "space_setting"];

/// What a device does with a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The chain doesn't reach `head_pos`: keep the change and fetch the chain. The author's
    /// signature checked, so it counts against that author's held changes (§8.1).
    Hold,
    /// The chain doesn't know the author yet: keep the change and fetch the chain. **Not
    /// authenticated**: anyone with the space key can make one under any device id, so the
    /// caller keeps these under their own cap, never against a member's quota.
    HoldUnknownAuthor,
    /// The entry at `head_pos` isn't the change's `head`: ask the author for it ([`backing`]).
    HeadMismatch,
    Accept,
    /// Counts as applied, with no effect.
    Refuse(Refused),
}

/// Why a change was refused. Each is counted per member and shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The author's device wasn't in the space at `head`, or was cut off before this change.
    NotAMember,
    /// An operation needs more than the author's role.
    NotAllowed { role: Role, needs: Role },
    /// An operation no role may make.
    BadOp(&'static str),
    /// The author couldn't show the steward-signed entry its `head` names.
    UnbackedHead,
}

/// Judges an opened space change against `chain` (steps 1 to 5 above).
pub fn judge(chain: &Chain, opened: &Opened) -> Result<Verdict> {
    let c = &opened.change;
    let change = &c.change;
    if change.group != chain.space() {
        return Err(SyncError::Protocol("a change of another space"));
    }
    let Some(device) = chain.device(change.author) else {
        return Ok(Verdict::HoldUnknownAuthor);
    };
    device
        .keys
        .verify_strict(&opened.bytes, &opened.signature)?;
    // A change made on a branch this device voided is judged at the last entry the
    // branches share (A1.4).
    let head_pos = match chain.voided_base(&c.head) {
        Some(base) => base,
        None if c.head_pos > chain.head_pos() => return Ok(Verdict::Hold),
        None if chain.hash_at(c.head_pos) != Some(c.head) => return Ok(Verdict::HeadMismatch),
        None => c.head_pos,
    };
    // The role comes from the chain's cutoffs, never from `change.epoch`: the epoch only says
    // which key sealed it, and a removed device can still seal under the old key.
    let Some(role) = author_role(chain, change.author, head_pos, change.seq) else {
        return Ok(Verdict::Refuse(Refused::NotAMember));
    };
    let marks = change
        .ops
        .iter()
        .filter(|op| super::marks::read(op).is_some())
        .count();
    if marks > super::marks::MAX_PER_CHANGE {
        return Ok(Verdict::Refuse(Refused::BadOp(
            "a change carries 8 removal marks at most",
        )));
    }
    for op in &change.ops {
        let needed = match super::marks::read(op) {
            Some(Ok(mark)) => {
                super::marks::needs(chain, &mark, head_pos, change.author, device.member)
            }
            Some(Err(why)) => Err(why),
            None => needs(op, device.member, change.author),
        };
        match needed {
            Err(why) => return Ok(Verdict::Refuse(Refused::BadOp(why))),
            Ok(needs) if role < needs => {
                return Ok(Verdict::Refuse(Refused::NotAllowed { role, needs }));
            }
            Ok(_) => {}
        }
    }
    Ok(Verdict::Accept)
}

/// After a [`Verdict::HeadMismatch`], what the author's answer shows. `claimed` is the entry
/// the author gave for its `head`, or `None` while there is no answer, whether the author
/// hasn't answered, said it has none, or the caller stopped waiting: **`None` never
/// refuses**, the change stays waiting (§8.1: a fetch that fails for now doesn't refuse), and
/// counts against its author's held changes.
/// - An entry with another hash isn't an answer: the change keeps waiting.
/// - An entry with the change's `head` is the author's own claim (the hash covers its bytes
///   and signature). If it is a second steward-signed entry at `head_pos`, the chain stops
///   ([`SyncError::ForkedChain`]). Otherwise, unreadable, at another position, not signed
///   by the steward or refused there, it refuses the change.
///
/// The change is judged again first, so a change that isn't the author's, or whose head
/// doesn't mismatch, gets what [`judge`] gives it. `chain` is not changed.
pub fn backing(chain: &Chain, opened: &Opened, claimed: Option<&Entry>) -> Result<Verdict> {
    let now = judge(chain, opened)?;
    if now != Verdict::HeadMismatch {
        return Ok(now);
    }
    let c = &opened.change;
    let Some(claimed) = claimed.filter(|e| e.hash() == c.head) else {
        return Ok(Verdict::HeadMismatch);
    };
    let unbacked = Ok(Verdict::Refuse(Refused::UnbackedHead));
    if claimed.position().ok() != Some(c.head_pos) {
        return unbacked;
    }
    match chain.clone().append(claimed.clone()) {
        Err(SyncError::ForkedChain) => Err(SyncError::ForkedChain),
        _ => unbacked,
    }
}

/// Whether an envelope is sealed under an epoch newer than any the chain knows: the device
/// then fetches the chain at once and holds the envelope until it has the key (§5.1).
pub fn newer_epoch(chain: &Chain, envelope: &[u8]) -> Result<bool> {
    let head = dn_sync::envelope::header(envelope)?;
    if head.group != chain.space() {
        return Err(SyncError::Protocol("an envelope of another space"));
    }
    Ok(head.epoch > chain.epoch())
}

/// The role `author`'s change `seq` is judged under: its member's role at `head_pos`, lowered
/// by each later cutoff of the device whose `last_seq` is below `seq`. `None` when the device
/// wasn't in the space at `head_pos` or a cutoff removed it before this change.
pub(crate) fn author_role(
    chain: &Chain,
    author: DeviceId,
    head_pos: u64,
    seq: u64,
) -> Option<Role> {
    let device = chain.device(author)?;
    if device.added_at > head_pos {
        return None;
    }
    let mut role = chain.role_at(device.member, head_pos)?;
    for cut in chain.cutoffs(author) {
        if cut.pos <= head_pos {
            // Already in the role at `head`, unless it removed the device.
            cut.role?;
        } else if seq > cut.last_seq {
            role = role.min(cut.role?);
        }
    }
    Some(role)
}

/// The least role that may make `op`, or why none may.
fn needs(op: &Op, member: MemberId, author: DeviceId) -> std::result::Result<Role, &'static str> {
    let own_comment = |id: &str| {
        id.strip_prefix(member.to_hex().as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|rest| !rest.is_empty())
    };
    match op {
        Op::Put {
            collection,
            id,
            fields,
        } => match collection.as_str() {
            SYNC_VECTOR if *id == author.to_hex() => Ok(Role::Viewer),
            SYNC_VECTOR => Err("a device writes only its own sync vector"),
            COMMENT => {
                if fields.len() != 1
                    || fields.get("removed") != Some(&serde_json::Value::Bool(true))
                {
                    Err("a comment is only ever marked removed")
                } else if own_comment(id) {
                    Ok(Role::Commenter)
                } else {
                    Ok(Role::Owner)
                }
            }
            c if EDITOR_FIELDS.contains(&c) => Ok(Role::Editor),
            c if OWNER_FIELDS.contains(&c) => Ok(Role::Owner),
            _ => Err("not a space collection that takes fields"),
        },
        Op::Append { collection, id, .. } => match collection.as_str() {
            COMMENT if own_comment(id) => Ok(Role::Commenter),
            COMMENT => Err("a comment's id starts with its author's member id"),
            c if EDITOR_APPEND.contains(&c) => Ok(Role::Editor),
            _ => Err("not a space collection that takes appends"),
        },
        Op::Purge { collection, .. } => {
            let c = collection.as_str();
            if c == COMMENT
                || EDITOR_FIELDS.contains(&c)
                || EDITOR_APPEND.contains(&c)
                || OWNER_FIELDS.contains(&c)
            {
                Ok(Role::Owner)
            } else {
                Err("not a space collection that can be purged")
            }
        }
    }
}

#[cfg(test)]
mod tests;
