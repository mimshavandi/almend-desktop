// SPDX-License-Identifier: Elastic-2.0
//! The signed messages of the Node role (ADR-0025 §7): the rules each kind fixes, and the
//! fields of the four a `Takeover` entry carries.
//!
//! These kinds use the envelope of ADR-0014 §6a ([`crate::signed`]), but the Node doesn't
//! check all of them. [`NodeMessage`] says, for each kind, who may sign it, who checks it,
//! which clock rule it uses and how long its nonce is kept; the later steps (move, takeover,
//! recovery) read their rules from it, so no step invents its own.
//!
//! The four kinds the membership chain checks inside a `Takeover` entry (claim, approval,
//! recover and recover-finish) also implement [`Kind`] here. A message is read with
//! [`signed::open_envelope`] and checked against the chain's own members, not a Node's device
//! list.

use crate::membership::HistoryKeys;
use crate::signed::{self, Kind, WINDOW_MS};
use dn_sync::b64;
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, PublicIdentity};
use serde::Deserialize;

/// Minutes a claim may be dated ahead of a device's own clock when it first sees it.
const AHEAD_MS: i64 = 5 * 60 * 1000;
/// How long a claim is kept, and how old it may be when first seen.
pub const CLAIM_LIFE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// The wait before a takeover without an approval, a recovery without the code, and a
/// `SetRecovery` without the code's signature (ADR-0025 §3, §4.2, §4.7).
pub const WAIT_MS: i64 = 72 * 60 * 60 * 1000;

/// One kind of message of the Node role.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeMessage {
    Move,
    MoveStop,
    Takeover,
    TakeoverApprove,
    TakeoverStop,
    Resolve,
    Recover,
    RecoverFinish,
}

/// Who checks a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedBy {
    /// The Node the message is for, like every kind of ADR-0014 §6a so far.
    OldNode,
    /// Every device in the group.
    EveryDevice,
    /// Both.
    OldNodeAndEveryDevice,
}

/// How a kind's `signed_at` is judged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockRule {
    /// Within ten minutes of the checker's clock either way ([`signed::WINDOW_MS`]).
    Window,
    /// Against the checker's own clock **when it first saw the message**: refused when dated
    /// more than 5 minutes ahead and, when `max_age_ms` is set, when older than that. A claim
    /// backdated by its signer gains nothing (ADR-0025 §4.2.2).
    FirstSeen {
        max_age_ms: Option<i64>,
        /// The device doesn't follow the message before this long has passed on its own clock
        /// since it first saw the message it answers.
        not_before_ms: Option<i64>,
    },
}

/// How long a nonce is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NonceKept {
    /// Two ten-minute windows ([`signed::NONCE_KEPT_MS`]).
    Window,
    /// The life of the move, claim or recovery it belongs to, and seven days more.
    SubjectPlus7Days,
}

/// What `node` means in a kind's envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeField {
    /// The old Node's id.
    OldNode,
    /// The Node id pinned at the message's `term - 1`; a device refuses a message whose
    /// `node` isn't the one it pins.
    PinnedAtPreviousTerm,
}

/// Why a first-seen clock rule refused a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockRefusal {
    /// Dated more than 5 minutes after the device first saw it.
    TooFarAhead,
    /// Older than the rule allows when first seen.
    TooOld,
    /// Not yet: the wait hasn't passed on the device's own clock.
    TooSoon,
}

impl NodeMessage {
    pub const ALL: [Self; 8] = [
        Self::Move,
        Self::MoveStop,
        Self::Takeover,
        Self::TakeoverApprove,
        Self::TakeoverStop,
        Self::Resolve,
        Self::Recover,
        Self::RecoverFinish,
    ];

    /// The label without its version: `dn-node-move`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Move => "dn-node-move",
            Self::MoveStop => "dn-node-move-stop",
            Self::Takeover => "dn-node-takeover",
            Self::TakeoverApprove => "dn-node-takeover-approve",
            Self::TakeoverStop => "dn-node-takeover-stop",
            Self::Resolve => "dn-node-resolve",
            Self::Recover => "dn-node-recover",
            Self::RecoverFinish => "dn-node-recover-finish",
        }
    }

    /// The device kinds that may sign it as members. A phone is never the Node and never
    /// moves it, but a phone stops a move or a claim, and approves and recovers as §4.2 and
    /// §4.7 say.
    pub fn signers(self) -> &'static [DeviceKind] {
        match self {
            Self::Move | Self::Takeover | Self::Resolve => &[DeviceKind::Desktop],
            Self::MoveStop
            | Self::TakeoverApprove
            | Self::TakeoverStop
            | Self::Recover
            | Self::RecoverFinish => &[DeviceKind::Desktop, DeviceKind::Phone],
        }
    }

    /// Whether the old Node's own key may sign it. A stop signed by the old Node holds a
    /// `lost` claim until an approval lists it (§4.2.2); the key is the one pinned at the
    /// claim's `term - 1`, never found by a member lookup.
    pub fn old_node_may_sign(self) -> bool {
        self == Self::TakeoverStop
    }

    pub fn checked_by(self) -> CheckedBy {
        match self {
            Self::Move => CheckedBy::OldNode,
            Self::MoveStop => CheckedBy::OldNodeAndEveryDevice,
            _ => CheckedBy::EveryDevice,
        }
    }

    pub fn clock(self) -> ClockRule {
        match self {
            Self::Move => ClockRule::Window,
            Self::MoveStop => ClockRule::FirstSeen {
                max_age_ms: None,
                not_before_ms: None,
            },
            Self::RecoverFinish => ClockRule::FirstSeen {
                max_age_ms: Some(CLAIM_LIFE_MS),
                not_before_ms: Some(WAIT_MS),
            },
            _ => ClockRule::FirstSeen {
                max_age_ms: Some(CLAIM_LIFE_MS),
                not_before_ms: None,
            },
        }
    }

    pub fn nonce_kept(self) -> NonceKept {
        match self {
            Self::Move => NonceKept::Window,
            _ => NonceKept::SubjectPlus7Days,
        }
    }

    pub fn node_field(self) -> NodeField {
        match self {
            Self::Move | Self::MoveStop => NodeField::OldNode,
            _ => NodeField::PinnedAtPreviousTerm,
        }
    }

    /// The most the signed bytes may be.
    pub fn max_message(self) -> usize {
        match self {
            Self::MoveStop | Self::TakeoverStop => 1024,
            Self::Move | Self::Takeover | Self::RecoverFinish => 2048,
            Self::TakeoverApprove | Self::Resolve | Self::Recover => 4096,
        }
    }

    /// Judges `signed_at` by this kind's clock rule. `now_ms` is the checker's clock. For a
    /// first-seen kind, `first_seen_ms` is when this device first saw the message it answers
    /// (the claim, for an approval or a stop; the message itself for a claim).
    pub fn check_clock(
        self,
        signed_at: i64,
        first_seen_ms: i64,
        now_ms: i64,
    ) -> Result<(), ClockRefusal> {
        match self.clock() {
            ClockRule::Window => {
                if (i128::from(signed_at) - i128::from(now_ms)).abs() > i128::from(WINDOW_MS) {
                    return Err(ClockRefusal::TooFarAhead);
                }
                Ok(())
            }
            ClockRule::FirstSeen {
                max_age_ms,
                not_before_ms,
            } => {
                if signed_at.saturating_sub(first_seen_ms) > AHEAD_MS {
                    return Err(ClockRefusal::TooFarAhead);
                }
                if max_age_ms.is_some_and(|age| first_seen_ms.saturating_sub(signed_at) > age) {
                    return Err(ClockRefusal::TooOld);
                }
                if not_before_ms.is_some_and(|wait| now_ms.saturating_sub(first_seen_ms) < wait) {
                    return Err(ClockRefusal::TooSoon);
                }
                Ok(())
            }
        }
    }

    /// When a nonce recorded at `recorded_at` may be dropped. `subject_ends_ms` is when the
    /// move, claim or recovery it belongs to ends (it is ignored for a `Window` kind).
    pub fn nonce_expires_at(self, recorded_at: i64, subject_ends_ms: i64) -> i64 {
        match self.nonce_kept() {
            NonceKept::Window => recorded_at.saturating_add(signed::NONCE_KEPT_MS),
            NonceKept::SubjectPlus7Days => subject_ends_ms
                .max(recorded_at)
                .saturating_add(CLAIM_LIFE_MS),
        }
    }
}

/// Why a takeover is claimed (ADR-0025 §4.2). A recovery (§4.7) is the third reason of the
/// `Takeover` entry; its claim is the `dn-node-recover` message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Unreachable,
    Lost,
    Recovery,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Lost => "lost",
            Self::Recovery => "recovery",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "unreachable" => Some(Self::Unreachable),
            "lost" => Some(Self::Lost),
            "recovery" => Some(Self::Recovery),
            _ => None,
        }
    }
}

fn hash(text: &str, what: &str) -> Result<[u8; 32], String> {
    b64::decode_array::<32>(text).ok_or_else(|| format!("{what} isn't a hash"))
}

fn keys(text: &str, what: &str) -> Result<PublicIdentity, String> {
    b64::decode_array::<64>(text)
        .map(|b| PublicIdentity::from_bytes(&b))
        .ok_or_else(|| format!("{what} isn't a pair of public keys"))
}

fn device(text: &str, what: &str) -> Result<DeviceId, String> {
    DeviceId::from_hex(text).ok_or_else(|| format!("{what} isn't a device id"))
}

fn old_holder(text: Option<&str>) -> Result<Option<DeviceId>, String> {
    text.map(|t| device(t, "old_holder")).transpose()
}

/// The fields every claim-like message repeats, so a device checks that they match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
    pub based_on: [u8; 32],
    pub term: u64,
    pub new_node: PublicIdentity,
    pub claimant: DeviceId,
    pub old_holder: Option<DeviceId>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimWire {
    based_on: String,
    term: u64,
    new_node: String,
    claimant: String,
    old_holder: Option<String>,
    reason: String,
}

/// `dn-node-takeover v1`: the claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim {
    pub about: About,
    pub reason: Reason,
}

impl Kind for Claim {
    const LABEL: &'static str = "dn-node-takeover";
    const MAX_MESSAGE: usize = 2048;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = Self;

    fn parse(fields: serde_json::Value) -> Result<Self, String> {
        let w: ClaimWire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        let reason = Reason::parse(&w.reason)
            .filter(|r| *r != Reason::Recovery)
            .ok_or("a claim's reason is `unreachable` or `lost`")?;
        Ok(Self {
            about: About {
                based_on: hash(&w.based_on, "based_on")?,
                term: w.term,
                new_node: keys(&w.new_node, "new_node")?,
                claimant: device(&w.claimant, "claimant")?,
                old_holder: old_holder(w.old_holder.as_deref())?,
            },
            reason,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApproveWire {
    claim_hash: String,
    based_on: String,
    term: u64,
    new_node: String,
    claimant: String,
    old_holder: Option<String>,
    overrides: Vec<String>,
}

/// `dn-node-takeover-approve v1`: a member's approval of one claim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approve {
    pub claim_hash: [u8; 32],
    pub about: About,
    /// The hash of every stop the approver has seen.
    pub overrides: Vec<[u8; 32]>,
}

/// The most stop hashes one approval lists (its 4 KiB cap).
pub const MAX_OVERRIDES: usize = 32;

impl Kind for Approve {
    const LABEL: &'static str = "dn-node-takeover-approve";
    const MAX_MESSAGE: usize = 4096;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop, DeviceKind::Phone];
    type Payload = Self;

    fn parse(fields: serde_json::Value) -> Result<Self, String> {
        let w: ApproveWire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        if w.overrides.len() > MAX_OVERRIDES {
            return Err(format!("an approval lists at most {MAX_OVERRIDES} stops"));
        }
        Ok(Self {
            claim_hash: hash(&w.claim_hash, "claim_hash")?,
            about: About {
                based_on: hash(&w.based_on, "based_on")?,
                term: w.term,
                new_node: keys(&w.new_node, "new_node")?,
                claimant: device(&w.claimant, "claimant")?,
                old_holder: old_holder(w.old_holder.as_deref())?,
            },
            overrides: w
                .overrides
                .iter()
                .map(|o| hash(o, "an override"))
                .collect::<Result<_, _>>()?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecoverWire {
    based_on: String,
    term: u64,
    new_node: String,
    new_device: String,
    old_holder: Option<String>,
}

/// `dn-node-recover v1`: a member starts the recovery of the Node onto a new desktop. The
/// code's signature, when the code is used, travels beside the message, over its bytes and
/// its signature, so it doesn't sign itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recover {
    pub based_on: [u8; 32],
    pub term: u64,
    pub new_node: PublicIdentity,
    /// The new desktop's keys, from the code it showed.
    pub new_device: PublicIdentity,
    pub old_holder: Option<DeviceId>,
}

impl Kind for Recover {
    const LABEL: &'static str = "dn-node-recover";
    const MAX_MESSAGE: usize = 4096;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop, DeviceKind::Phone];
    type Payload = Self;

    fn parse(fields: serde_json::Value) -> Result<Self, String> {
        let w: RecoverWire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        Ok(Self {
            based_on: hash(&w.based_on, "based_on")?,
            term: w.term,
            new_node: keys(&w.new_node, "new_node")?,
            new_device: keys(&w.new_device, "new_device")?,
            old_holder: old_holder(w.old_holder.as_deref())?,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishWire {
    recovery_hash: String,
    history_keys: HistoryKeys,
}

/// `dn-node-recover-finish v1`: the person taps Finish recovery after the wait.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverFinish {
    pub recovery_hash: [u8; 32],
    /// The group's keys wrapped to the new Node.
    pub history_keys: HistoryKeys,
}

impl Kind for RecoverFinish {
    const LABEL: &'static str = "dn-node-recover-finish";
    const MAX_MESSAGE: usize = 2048;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop, DeviceKind::Phone];
    type Payload = Self;

    fn parse(fields: serde_json::Value) -> Result<Self, String> {
        let w: FinishWire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        Ok(Self {
            recovery_hash: hash(&w.recovery_hash, "recovery_hash")?,
            history_keys: w.history_keys,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: i64 = 60 * 60 * 1000;

    #[test]
    fn the_table_matches_the_adr() {
        use NodeMessage::*;
        // Every label is its own and starts with the ADR's prefix.
        let mut labels: Vec<_> = NodeMessage::ALL.iter().map(|k| k.label()).collect();
        assert!(labels.iter().all(|l| l.starts_with("dn-node-")));
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), 8);
        // A move is for the old Node, signed by a desktop and never by a phone.
        assert_eq!(Move.signers(), &[DeviceKind::Desktop]);
        assert_eq!(Move.checked_by(), CheckedBy::OldNode);
        assert_eq!(Move.clock(), ClockRule::Window);
        assert_eq!(Move.nonce_kept(), NonceKept::Window);
        assert_eq!(Move.node_field(), NodeField::OldNode);
        // A claim is checked by every device and signed by a desktop.
        assert_eq!(Takeover.signers(), &[DeviceKind::Desktop]);
        assert_eq!(Takeover.checked_by(), CheckedBy::EveryDevice);
        assert_eq!(Takeover.node_field(), NodeField::PinnedAtPreviousTerm);
        // Phones stop a move or a claim; only the claim's stop may be signed by the old Node.
        assert!(MoveStop.signers().contains(&DeviceKind::Phone));
        assert!(TakeoverStop.signers().contains(&DeviceKind::Phone));
        assert!(TakeoverStop.old_node_may_sign());
        assert!(
            NodeMessage::ALL
                .iter()
                .filter(|k| **k != TakeoverStop)
                .all(|k| !k.old_node_may_sign())
        );
        // Nobody but a desktop signs a move, a claim or a resolution.
        for k in [Move, Takeover, Resolve] {
            assert_eq!(k.signers(), &[DeviceKind::Desktop], "{k:?}");
        }
        // No kind is signed by the Node's own device kind.
        assert!(
            NodeMessage::ALL
                .iter()
                .all(|k| !k.signers().contains(&DeviceKind::Node))
        );
        // Sizes.
        assert_eq!(MoveStop.max_message(), 1024);
        assert_eq!(TakeoverApprove.max_message(), 4096);
        assert_eq!(RecoverFinish.max_message(), 2048);
    }

    #[test]
    fn the_kinds_the_chain_reads_agree_with_the_table() {
        assert_eq!(Claim::LABEL, NodeMessage::Takeover.label());
        assert_eq!(Claim::SIGNERS, NodeMessage::Takeover.signers());
        assert_eq!(Claim::MAX_MESSAGE, NodeMessage::Takeover.max_message());
        assert_eq!(Approve::LABEL, NodeMessage::TakeoverApprove.label());
        assert_eq!(Approve::SIGNERS, NodeMessage::TakeoverApprove.signers());
        assert_eq!(
            Approve::MAX_MESSAGE,
            NodeMessage::TakeoverApprove.max_message()
        );
        assert_eq!(Recover::LABEL, NodeMessage::Recover.label());
        assert_eq!(Recover::SIGNERS, NodeMessage::Recover.signers());
        assert_eq!(Recover::MAX_MESSAGE, NodeMessage::Recover.max_message());
        assert_eq!(RecoverFinish::LABEL, NodeMessage::RecoverFinish.label());
        assert_eq!(RecoverFinish::SIGNERS, NodeMessage::RecoverFinish.signers());
        assert_eq!(
            RecoverFinish::MAX_MESSAGE,
            NodeMessage::RecoverFinish.max_message()
        );
    }

    #[test]
    fn a_move_uses_the_ten_minute_window() {
        let now = 1_000 * H;
        let m = NodeMessage::Move;
        assert!(m.check_clock(now + 9 * 60_000, now, now).is_ok());
        assert_eq!(
            m.check_clock(now + 11 * 60_000, now, now),
            Err(ClockRefusal::TooFarAhead)
        );
        assert_eq!(
            m.check_clock(now - 11 * 60_000, now, now),
            Err(ClockRefusal::TooFarAhead)
        );
    }

    #[test]
    fn a_claim_is_judged_by_the_clock_when_first_seen() {
        let seen = 1_000 * H;
        let k = NodeMessage::Takeover;
        // Up to 5 minutes ahead is fine; more is not.
        assert!(k.check_clock(seen + 4 * 60_000, seen, seen).is_ok());
        assert_eq!(
            k.check_clock(seen + 6 * 60_000, seen, seen),
            Err(ClockRefusal::TooFarAhead)
        );
        // Seven days old is fine; more is not.
        assert!(k.check_clock(seen - 7 * 24 * H, seen, seen).is_ok());
        assert_eq!(
            k.check_clock(seen - 7 * 24 * H - 1, seen, seen),
            Err(ClockRefusal::TooOld)
        );
        // A stop has no age limit.
        assert!(
            NodeMessage::MoveStop
                .check_clock(seen - 30 * 24 * H, seen, seen)
                .is_ok()
        );
    }

    #[test]
    fn finishing_a_recovery_waits_72_hours_on_the_devices_own_clock() {
        let seen = 1_000 * H;
        let k = NodeMessage::RecoverFinish;
        assert_eq!(
            k.check_clock(seen, seen, seen + 71 * H),
            Err(ClockRefusal::TooSoon)
        );
        assert!(k.check_clock(seen, seen, seen + 72 * H).is_ok());
    }

    #[test]
    fn a_nonce_is_kept_by_the_rule_of_its_kind() {
        let t = 5_000;
        assert_eq!(
            NodeMessage::Move.nonce_expires_at(t, 0),
            t + signed::NONCE_KEPT_MS
        );
        // A claim's nonce lives as long as the claim, and seven days more.
        assert_eq!(
            NodeMessage::TakeoverStop.nonce_expires_at(t, t + 3 * H),
            t + 3 * H + CLAIM_LIFE_MS
        );
        // It never expires before it was recorded plus seven days.
        assert_eq!(
            NodeMessage::TakeoverStop.nonce_expires_at(t, 0),
            t + CLAIM_LIFE_MS
        );
    }

    #[test]
    fn a_claim_needs_every_field_and_no_other() {
        let good = serde_json::json!({
            "based_on": b64::encode(&[1u8; 32]),
            "term": 1,
            "new_node": b64::encode(&[2u8; 64]),
            "claimant": "00112233445566778899aabbccddeeff",
            "old_holder": null,
            "reason": "lost",
        });
        let claim = Claim::parse(good.clone()).unwrap();
        assert_eq!(claim.reason, Reason::Lost);
        assert_eq!(claim.about.old_holder, None);
        // A recovery isn't claimed with this message.
        let mut recovery = good.clone();
        recovery["reason"] = "recovery".into();
        assert!(Claim::parse(recovery).is_err());
        let mut extra = good.clone();
        extra["bonus"] = 1.into();
        assert!(Claim::parse(extra).is_err());
        let mut short = good;
        short.as_object_mut().unwrap().remove("claimant");
        assert!(Claim::parse(short).is_err());
    }

    #[test]
    fn an_approval_lists_at_most_32_stops() {
        let about = |n: usize| {
            serde_json::json!({
                "claim_hash": b64::encode(&[1u8; 32]),
                "based_on": b64::encode(&[1u8; 32]),
                "term": 1,
                "new_node": b64::encode(&[2u8; 64]),
                "claimant": "00112233445566778899aabbccddeeff",
                "old_holder": "00112233445566778899aabbccddee00",
                "overrides": vec![b64::encode(&[3u8; 32]); n],
            })
        };
        assert_eq!(Approve::parse(about(32)).unwrap().overrides.len(), 32);
        assert!(Approve::parse(about(33)).is_err());
    }
}
