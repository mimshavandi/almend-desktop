// SPDX-License-Identifier: Elastic-2.0
//! The entries that move the Node's role, and the recovery code's key (ADR-0025 §3, §4).
//!
//! - [`Handover`]: the old Node hands the role to a desktop that agreed. Signed by the old
//!   Node. Retires the old Node identity; the next entry is a `Rotate` that leaves it out.
//! - [`Takeover`]: a desktop takes the role when the old Node is gone, or recovers it from a
//!   phone's authority. Signed by the **new** Node. It removes exactly the old Node and its
//!   holder, rotates the group key and carries the signed messages that justify it.
//! - [`SetRecovery`]: replaces or revokes the recovery code's public key.
//!
//! **What these checks decide and what they don't.** Here a device checks everything the
//! entry and the chain say by themselves: terms, hashes, signatures of the members and
//! messages inside it, that the messages repeat the entry's fields, who is removed, and that
//! the rotation covers exactly the members left. Whether a takeover is **effective** depends
//! on time and on what this device saw (the 24 or 72 hours, the stops, whether the old Node
//! was seen, ADR-0025 §4.2.2); a device judges that from its own first-seen records before it
//! appends a `Takeover`, with [`crate::node_kinds::NodeMessage::check_clock`]. Likewise a
//! `SetRecovery` is ignored once a recovery has started (§3), which only the device that saw
//! the `dn-node-recover` message knows.

use super::{
    AddBody, Chain, Entry, Event, HistoryKeys, NodeChain, RemoveBody, RotateBody, Wrapped, device,
    parse_identity, parse_kind, wrap,
};
use crate::envelope::GroupKey;
use crate::node_kinds::{Approve, Claim, Reason, Recover, RecoverFinish, WAIT_MS};
use crate::signed::{self, Kind};
use aws_lc_rs::digest::{SHA256, digest};
use dn_plugin_api::canonical_json;
use dn_sync::b64;
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, DeviceKeys, PublicIdentity};
use dn_sync::{Result, SyncError};
use serde::{Deserialize, Serialize};

/// A signed message carried inside an entry, in base64url: its signed bytes and its
/// signature.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedMessage {
    pub bytes: String,
    pub signature: String,
}

impl SignedMessage {
    pub fn new(bytes: &[u8], signature: &[u8; 64]) -> Self {
        Self {
            bytes: b64::encode(bytes),
            signature: b64::encode(signature),
        }
    }

    fn decode(&self) -> Result<(Vec<u8>, [u8; 64])> {
        Ok((
            b64::decode(&self.bytes).ok_or(SyncError::Protocol("a message isn't base64"))?,
            sig64(&self.signature)?,
        ))
    }

    /// SHA-256 of the signed bytes and the signature: what `claim_hash` and `recovery_hash`
    /// name, and what a stop is called in `overrides`.
    pub fn hash(&self) -> Result<[u8; 32]> {
        let (bytes, signature) = self.decode()?;
        Ok(message_hash(&bytes, &signature))
    }
}

/// SHA-256 of a message's signed bytes and signature.
pub fn message_hash(bytes: &[u8], signature: &[u8; 64]) -> [u8; 32] {
    let mut input = bytes.to_vec();
    input.extend_from_slice(signature);
    let mut h = [0u8; 32];
    h.copy_from_slice(digest(&SHA256, &input).as_ref());
    h
}

/// The old Node hands the role to a desktop that agreed (ADR-0025 §3, §4.1).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handover {
    /// The new Node's two public keys.
    pub new_node: String,
    /// The holder the chain names now; devices check it.
    pub old_holder: Option<String>,
    /// The target's device id: a current desktop member. It holds the role from now on.
    pub holder: String,
    /// The hash of the entry before this one.
    pub based_on: String,
    /// The last change from the old Node identity that is accepted (it stops counting after).
    pub last_seq: u64,
    /// The new Node key's signature over the same facts.
    pub accepted_by_new: String,
    /// The target's device-key signature over the group, the term, `based_on` and `new_node`.
    pub target_statement: String,
    /// The group's keys up to now, wrapped to the new Node.
    pub history_keys: HistoryKeys,
}

/// A desktop takes the role, or recovers it (ADR-0025 §3, §4.2, §4.7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Takeover {
    pub new_node: String,
    /// The claimant's device id (for a recovery, the new desktop's).
    pub holder: String,
    /// Read from the chain, never chosen by the claimant.
    pub old_holder: Option<String>,
    pub based_on: String,
    /// `unreachable`, `lost` or `recovery`.
    pub reason: String,
    /// The signed `dn-node-takeover` message; `null` for a recovery.
    pub claim: Option<SignedMessage>,
    /// The signed `dn-node-takeover-approve` message, or `null`.
    pub approval: Option<SignedMessage>,
    /// The hash of every stop known, each listed by the approval.
    pub overrides: Vec<String>,
    /// Exactly the old Node identity and `old_holder` (when it isn't `null`).
    pub removes: Vec<RemoveBody>,
    /// The new group key, wrapped to the members left, the new Node and, for a recovery, the
    /// new desktop.
    pub rotate: RotateBody,
    pub history_keys: HistoryKeys,
    /// For a recovery, exactly one: the new desktop. Empty for any other reason.
    pub adds: Vec<AddBody>,
    /// The signed `dn-node-recover` message (a recovery only).
    pub recover: Option<SignedMessage>,
    /// The signed `dn-node-recover-finish` message (a recovery without the code).
    pub recover_finish: Option<SignedMessage>,
    /// The recovery code's signature over the recover message's bytes and signature (a
    /// recovery with the code). It consumes the code: the chain has none afterwards.
    pub recovery_signature: Option<String>,
}

/// Replaces or revokes the recovery code's public key (ADR-0025 §3, §4.7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetRecovery {
    /// The new key, or `null` to revoke the code.
    pub recovery_key: Option<String>,
    /// Required when the chain has a code, and refused when it hasn't.
    pub proof: Option<RecoveryProof>,
}

/// What lets a `SetRecovery` replace the code now in force.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "snake_case", deny_unknown_fields)]
pub enum RecoveryProof {
    /// The old code's signature, made with its key.
    Code { signature: String },
    /// The change waited 72 hours with a notice and Cancel, and a member's device key then
    /// confirmed it.
    Waited {
        proposed_at: i64,
        confirmed_by: String,
        confirmed_at: i64,
        signature: String,
    },
}

fn sig64(text: &str) -> Result<[u8; 64]> {
    b64::decode_array::<64>(text).ok_or(SyncError::Protocol("a signature isn't 64 bytes"))
}

fn hash32(text: &str) -> Result<[u8; 32]> {
    b64::decode_array::<32>(text).ok_or(SyncError::Protocol("a hash isn't 32 bytes"))
}

pub(super) fn parse_recovery_key(text: &str) -> Result<[u8; 32]> {
    b64::decode_array::<32>(text).ok_or(SyncError::Protocol("bad recovery key"))
}

/// A label, `v1`, a newline and the fields in canonical JSON: what a member or the code
/// signs for a statement that isn't an envelope message.
fn statement(label: &str, fields: &serde_json::Value) -> Result<Vec<u8>> {
    let mut out = format!("{label} v1\n").into_bytes();
    out.extend(
        canonical_json(fields)
            .map_err(|_| SyncError::Protocol("a statement has no canonical form"))?,
    );
    Ok(out)
}

fn target_bytes(group: &[u8; 16], term: u64, based_on: &str, new_node: &str) -> Result<Vec<u8>> {
    statement(
        "dn-node-target",
        &serde_json::json!({
            "group": b64::encode(group), "term": term, "based_on": based_on, "new_node": new_node,
        }),
    )
}

#[allow(clippy::too_many_arguments)]
fn accept_bytes(
    group: &[u8; 16],
    term: u64,
    based_on: &str,
    new_node: &str,
    old_holder: Option<&str>,
    holder: &str,
    last_seq: u64,
) -> Result<Vec<u8>> {
    statement(
        "dn-node-accept",
        &serde_json::json!({
            "group": b64::encode(group), "term": term, "based_on": based_on,
            "new_node": new_node, "old_holder": old_holder, "holder": holder,
            "last_seq": last_seq,
        }),
    )
}

fn recovery_set_bytes(
    group: &[u8; 16],
    term: u64,
    based_on: &str,
    recovery_key: Option<&str>,
) -> Result<Vec<u8>> {
    statement(
        "dn-recovery-set",
        &serde_json::json!({
            "group": b64::encode(group), "term": term, "based_on": based_on,
            "recovery_key": recovery_key,
        }),
    )
}

fn recovery_confirm_bytes(
    group: &[u8; 16],
    term: u64,
    based_on: &str,
    recovery_key: Option<&str>,
    proposed_at: i64,
    confirmed_at: i64,
) -> Result<Vec<u8>> {
    statement(
        "dn-recovery-confirm",
        &serde_json::json!({
            "group": b64::encode(group), "term": term, "based_on": based_on,
            "recovery_key": recovery_key, "proposed_at": proposed_at,
            "confirmed_at": confirmed_at,
        }),
    )
}

/// The recovery code's key as an identity, only to reuse the strict Ed25519 check.
fn code_identity(key: &[u8; 32]) -> PublicIdentity {
    PublicIdentity {
        ed25519: *key,
        x25519: [0; 32],
    }
}

impl Chain {
    /// What the target desktop signs to accept the role (`target_statement`), for a handover
    /// that would be written next with `new_node` as the new Node.
    pub fn target_statement_bytes(&self, new_node: &PublicIdentity) -> Result<Vec<u8>> {
        target_bytes(
            &self.group.0,
            self.st.term + 1,
            &self.head_hash_text(),
            &b64::encode(&new_node.to_bytes()),
        )
    }

    /// What the new Node's key signs to accept (`accepted_by_new`).
    pub fn handover_accept_bytes(
        &self,
        new_node: &PublicIdentity,
        holder: DeviceId,
        last_seq: u64,
    ) -> Result<Vec<u8>> {
        accept_bytes(
            &self.group.0,
            self.st.term + 1,
            &self.head_hash_text(),
            &b64::encode(&new_node.to_bytes()),
            self.st.holder.map(|d| d.to_hex()).as_deref(),
            &holder.to_hex(),
            last_seq,
        )
    }

    /// What the old code's key signs to replace itself with `recovery_key`.
    pub fn recovery_set_statement(&self, recovery_key: Option<[u8; 32]>) -> Result<Vec<u8>> {
        recovery_set_bytes(
            &self.group.0,
            self.st.term,
            &self.head_hash_text(),
            recovery_key.map(|k| b64::encode(&k)).as_deref(),
        )
    }

    /// What a member's device key signs to confirm a proposed change of the code after the
    /// wait.
    pub fn recovery_confirm_statement(
        &self,
        recovery_key: Option<[u8; 32]>,
        proposed_at: i64,
        confirmed_at: i64,
    ) -> Result<Vec<u8>> {
        recovery_confirm_bytes(
            &self.group.0,
            self.st.term,
            &self.head_hash_text(),
            recovery_key.map(|k| b64::encode(&k)).as_deref(),
            proposed_at,
            confirmed_at,
        )
    }

    /// `old_holder` as an entry or message wrote it is the holder the chain names.
    fn check_old_holder(&self, old_holder: Option<&str>) -> Result<()> {
        if old_holder.map(device).transpose()? != self.st.holder {
            return Err(SyncError::Protocol(
                "old_holder isn't the holder the chain names",
            ));
        }
        Ok(())
    }

    /// A current member of one of `kinds`, whose key checks `bytes` and `signature`.
    fn member_signed(
        &self,
        id: DeviceId,
        kinds: &[DeviceKind],
        bytes: &[u8],
        signature: &[u8; 64],
    ) -> Result<()> {
        let m = self
            .st
            .members
            .get(&id)
            .filter(|m| m.removed.is_none())
            .ok_or(SyncError::UnknownDevice)?;
        if !kinds.contains(&m.kind) {
            return Err(SyncError::Protocol(
                "a device of that kind can't sign this message",
            ));
        }
        m.keys.verify_strict(bytes, signature)
    }

    /// Reads one message of kind `K`, checks its signer is a current member of a kind `K`
    /// allows and that it is for this Node, and returns who signed it and its payload.
    fn read_message<K: Kind>(&self, m: &SignedMessage) -> Result<(signed::Envelope, K::Payload)> {
        let (bytes, signature) = m.decode()?;
        let opened = signed::open_envelope::<K>(&bytes)
            .map_err(|_| SyncError::Protocol("a message in the entry isn't in its signed form"))?;
        let envelope = opened.envelope;
        self.member_signed(envelope.signer, K::SIGNERS, &bytes, &signature)?;
        if envelope.node != self.st.node.id() {
            return Err(SyncError::Protocol(
                "a message in the entry is for another Node",
            ));
        }
        let (_, payload) = opened
            .payload::<K>()
            .map_err(|_| SyncError::Protocol("a message in the entry has bad fields"))?;
        Ok((envelope, payload))
    }

    pub(super) fn apply_handover(&mut self, term: u64, prev: &str, h: &Handover) -> Result<()> {
        if term != self.st.term + 1 {
            return Err(SyncError::Protocol("a handover raises the term by one"));
        }
        if h.based_on != prev {
            return Err(SyncError::Protocol("a handover names the entry before it"));
        }
        self.check_old_holder(h.old_holder.as_deref())?;
        let new_node = parse_identity(&h.new_node)?;
        self.check_new_keys(&new_node)?;
        let holder = device(&h.holder)?;
        let target = self
            .st
            .members
            .get(&holder)
            .filter(|m| m.removed.is_none() && m.kind == DeviceKind::Desktop)
            .ok_or(SyncError::Protocol("the target isn't a current desktop"))?;
        target.keys.verify_strict(
            &target_bytes(&self.group.0, term, prev, &h.new_node)?,
            &sig64(&h.target_statement)?,
        )?;
        new_node.verify_strict(
            &accept_bytes(
                &self.group.0,
                term,
                prev,
                &h.new_node,
                h.old_holder.as_deref(),
                &h.holder,
                h.last_seq,
            )?,
            &sig64(&h.accepted_by_new)?,
        )?;
        let k = &h.history_keys;
        self.check_history(k.epoch, &k.key, &k.earlier, &new_node)?;
        self.replace_node(new_node, holder, h.last_seq)?;
        // The group key is rotated next, leaving the retired identity out.
        self.st.must_rotate = true;
        Ok(())
    }

    /// The old Node identity stops counting after `last_seq`; the new one is a member.
    fn replace_node(
        &mut self,
        new_node: PublicIdentity,
        holder: DeviceId,
        last_seq: u64,
    ) -> Result<()> {
        let old = self.st.node.id();
        let name = self
            .st
            .members
            .get(&old)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        self.remove_member(old, last_seq)?;
        self.st.members.insert(
            new_node.id(),
            super::Member {
                keys: new_node,
                name,
                kind: DeviceKind::Node,
                removed: None,
            },
        );
        self.st.nodes.push(new_node);
        self.st.node = new_node;
        self.st.term += 1;
        self.st.holder = Some(holder);
        Ok(())
    }

    pub(super) fn apply_takeover(&mut self, term: u64, prev: &str, t: &Takeover) -> Result<()> {
        if term != self.st.term + 1 {
            return Err(SyncError::Protocol("a takeover raises the term by one"));
        }
        if t.based_on != prev {
            return Err(SyncError::Protocol(
                "a takeover must name the entry this device holds last",
            ));
        }
        self.check_old_holder(t.old_holder.as_deref())?;
        let old_holder = self.st.holder;
        let new_node = parse_identity(&t.new_node)?;
        self.check_new_keys(&new_node)?;
        let holder = device(&t.holder)?;
        if Some(holder) == old_holder || holder == self.st.node.id() {
            return Err(SyncError::Protocol(
                "the claimant can't be the Node it replaces",
            ));
        }
        let reason = Reason::parse(&t.reason).ok_or(SyncError::Protocol("bad takeover reason"))?;

        // Exactly the old Node identity and its holder go, and the claimant asked for it.
        let mut expected = vec![self.st.node.id()];
        // A holder that was never added (a `Create` can name one before its `Add`) has
        // nothing to remove.
        expected.extend(
            old_holder.filter(|h| self.st.members.get(h).is_some_and(|m| m.removed.is_none())),
        );
        let mut asked: Vec<DeviceId> = t
            .removes
            .iter()
            .map(|r| device(&r.device))
            .collect::<Result<_>>()?;
        asked.sort();
        expected.sort();
        if asked != expected {
            return Err(SyncError::Protocol(
                "a takeover removes exactly the old Node and its holder",
            ));
        }
        for r in &t.removes {
            if device(&r.requested_by)? != holder {
                return Err(SyncError::Protocol(
                    "a takeover is requested by the claimant",
                ));
            }
        }

        let prev_hash = hash32(prev)?;
        let code_used = if reason == Reason::Recovery {
            self.check_recovery(t, term, &prev_hash, &new_node, holder, old_holder)?
        } else {
            self.check_claim(t, term, &prev_hash, &new_node, holder, old_holder, reason)?;
            false
        };

        let k = &t.history_keys;
        self.check_history(k.epoch, &k.key, &k.earlier, &new_node)?;
        // The state after the removes and adds: what the rotation must cover.
        for r in &t.removes {
            self.remove_member(device(&r.device)?, r.last_seq)?;
        }
        let name = self
            .st
            .members
            .get(&self.st.node.id())
            .map(|m| m.name.clone())
            .unwrap_or_default();
        self.st.members.insert(
            new_node.id(),
            super::Member {
                keys: new_node,
                name,
                kind: DeviceKind::Node,
                removed: None,
            },
        );
        if reason == Reason::Recovery {
            let add = &t.adds[0];
            if parse_kind(&add.kind)? != DeviceKind::Desktop {
                return Err(SyncError::Protocol("the new Node's computer is a desktop"));
            }
            self.add_member(add)?;
        }
        self.check_rotate(&t.rotate)?;
        self.st.epoch = t.rotate.epoch;
        self.st.nodes.push(new_node);
        self.st.node = new_node;
        self.st.term = term;
        self.st.holder = Some(holder);
        self.st.must_rotate = false;
        if code_used {
            self.st.recovery_key = None;
        }
        Ok(())
    }

    /// The claim and approval of an `unreachable` or `lost` takeover (§4.2).
    #[allow(clippy::too_many_arguments)]
    fn check_claim(
        &self,
        t: &Takeover,
        term: u64,
        prev_hash: &[u8; 32],
        new_node: &PublicIdentity,
        holder: DeviceId,
        old_holder: Option<DeviceId>,
        reason: Reason,
    ) -> Result<()> {
        if t.recover.is_some()
            || t.recover_finish.is_some()
            || t.recovery_signature.is_some()
            || !t.adds.is_empty()
        {
            return Err(SyncError::Protocol(
                "only a recovery carries recovery messages or adds",
            ));
        }
        let claim_msg = t
            .claim
            .as_ref()
            .ok_or(SyncError::Protocol("a takeover carries its claim"))?;
        let (env, claim) = self.read_message::<Claim>(claim_msg)?;
        let about = &claim.about;
        if env.signer != holder
            || about.claimant != holder
            || about.based_on != *prev_hash
            || about.term != term
            || about.new_node != *new_node
            || about.old_holder != old_holder
            || claim.reason != reason
        {
            return Err(SyncError::Protocol(
                "the claim doesn't match the takeover that carries it",
            ));
        }
        let listed: Vec<[u8; 32]> = t
            .overrides
            .iter()
            .map(|o| hash32(o))
            .collect::<Result<_>>()?;
        let Some(approval_msg) = &t.approval else {
            if !listed.is_empty() {
                return Err(SyncError::Protocol(
                    "stops are only overridden by an approval that lists them",
                ));
            }
            if reason == Reason::Lost {
                return Err(SyncError::Protocol(
                    "a lost claim always needs a qualifying approval",
                ));
            }
            return Ok(());
        };
        let (aenv, approval) = self.read_message::<Approve>(approval_msg)?;
        // The claimant and the computer being replaced never approve.
        if aenv.signer == holder || Some(aenv.signer) == old_holder {
            return Err(SyncError::Protocol(
                "an approval comes from a device other than the claimant and the old holder",
            ));
        }
        if approval.claim_hash != claim_msg.hash()?
            || approval.about != *about
            || listed.iter().any(|h| !approval.overrides.contains(h))
        {
            return Err(SyncError::Protocol(
                "the approval doesn't match the claim, or doesn't list every stop",
            ));
        }
        Ok(())
    }

    /// A recovery's messages (§4.7). Returns whether the recovery code was used.
    fn check_recovery(
        &self,
        t: &Takeover,
        term: u64,
        prev_hash: &[u8; 32],
        new_node: &PublicIdentity,
        holder: DeviceId,
        old_holder: Option<DeviceId>,
    ) -> Result<bool> {
        if t.claim.is_some() || t.approval.is_some() || !t.overrides.is_empty() {
            return Err(SyncError::Protocol(
                "a recovery has no claim, approval or stops",
            ));
        }
        let [add] = t.adds.as_slice() else {
            return Err(SyncError::Protocol("a recovery adds exactly one desktop"));
        };
        let recover_msg = t.recover.as_ref().ok_or(SyncError::Protocol(
            "a recovery carries its recover message",
        ))?;
        let (env, recover) = self.read_message::<Recover>(recover_msg)?;
        if recover.based_on != *prev_hash
            || recover.term != term
            || recover.new_node != *new_node
            || recover.new_device.id() != holder
            || recover.old_holder != old_holder
            || parse_identity(&add.keys)? != recover.new_device
        {
            return Err(SyncError::Protocol(
                "the recover message doesn't match the takeover that carries it",
            ));
        }
        // The phone that signed it never is the computer being replaced.
        if Some(env.signer) == old_holder {
            return Err(SyncError::Protocol(
                "a recovery isn't signed by the computer it replaces",
            ));
        }
        let (bytes, signature) = recover_msg.decode()?;
        match (&t.recover_finish, &t.recovery_signature) {
            (Some(finish_msg), None) => {
                let (fenv, finish) = self.read_message::<RecoverFinish>(finish_msg)?;
                if fenv.signer != env.signer
                    || fenv.replaces != Some(env.nonce)
                    || finish.recovery_hash != message_hash(&bytes, &signature)
                    || finish.history_keys != t.history_keys
                {
                    return Err(SyncError::Protocol(
                        "the finish message doesn't match the recover message",
                    ));
                }
                Ok(false)
            }
            (None, Some(code_signature)) => {
                let key = self
                    .st
                    .recovery_key
                    .ok_or(SyncError::Protocol("this group has no recovery code"))?;
                let mut signed_over = bytes;
                signed_over.extend_from_slice(&signature);
                code_identity(&key).verify_strict(&signed_over, &sig64(code_signature)?)?;
                Ok(true)
            }
            _ => Err(SyncError::Protocol(
                "a recovery carries its finish message or the code's signature, not both",
            )),
        }
    }

    pub(super) fn apply_set_recovery(&mut self, prev: &str, s: &SetRecovery) -> Result<()> {
        let new = s
            .recovery_key
            .as_deref()
            .map(parse_recovery_key)
            .transpose()?;
        match (self.st.recovery_key, &s.proof) {
            (None, None) => {}
            (None, Some(_)) => {
                return Err(SyncError::Protocol("there is no recovery code to prove"));
            }
            (Some(_), None) => {
                return Err(SyncError::Protocol(
                    "replacing the recovery code needs the old code's signature or the confirmed wait",
                ));
            }
            (Some(current), Some(RecoveryProof::Code { signature })) => {
                let bytes = recovery_set_bytes(
                    &self.group.0,
                    self.st.term,
                    prev,
                    s.recovery_key.as_deref(),
                )?;
                code_identity(&current).verify_strict(&bytes, &sig64(signature)?)?;
            }
            (
                Some(_),
                Some(RecoveryProof::Waited {
                    proposed_at,
                    confirmed_by,
                    confirmed_at,
                    signature,
                }),
            ) => {
                // The computer that holds the Node also holds its key: it can't be the one
                // that confirms a change the Node key makes.
                if device(confirmed_by)? == self.st.node.id()
                    || Some(device(confirmed_by)?) == self.st.holder
                {
                    return Err(SyncError::Protocol(
                        "the holder of the Node can't confirm a change of the recovery code",
                    ));
                }
                if confirmed_at.saturating_sub(*proposed_at) < WAIT_MS {
                    return Err(SyncError::Protocol(
                        "a recovery code change waits 72 hours before it is confirmed",
                    ));
                }
                let bytes = recovery_confirm_bytes(
                    &self.group.0,
                    self.st.term,
                    prev,
                    s.recovery_key.as_deref(),
                    *proposed_at,
                    *confirmed_at,
                )?;
                self.member_signed(
                    device(confirmed_by)?,
                    &[DeviceKind::Desktop, DeviceKind::Phone],
                    &bytes,
                    &sig64(signature)?,
                )?;
            }
        }
        self.st.recovery_key = new;
        Ok(())
    }
}

/// What a `Handover` needs from the people who agreed to it.
pub struct HandoverParts<'a> {
    pub new_node: PublicIdentity,
    /// The target desktop's device id.
    pub holder: DeviceId,
    pub last_seq: u64,
    /// The target's signature over [`Chain::target_statement_bytes`].
    pub target_statement: [u8; 64],
    /// The new Node's signature over [`Chain::handover_accept_bytes`].
    pub accepted_by_new: [u8; 64],
    /// Every earlier epoch's key, to wrap to the new Node.
    pub earlier_keys: &'a [GroupKey],
}

/// What a `Takeover` needs from the people and messages behind it.
pub struct TakeoverParts<'a> {
    /// The claimant's device id (for a recovery, the new desktop's).
    pub holder: DeviceId,
    pub reason: Reason,
    /// The signed claim and its signature (not for a recovery).
    pub claim: Option<(Vec<u8>, [u8; 64])>,
    pub approval: Option<(Vec<u8>, [u8; 64])>,
    /// The stops known, as their hashes.
    pub overrides: Vec<[u8; 32]>,
    /// The last change accepted from the old Node identity and from its holder.
    pub old_node_last_seq: u64,
    pub old_holder_last_seq: u64,
    /// A recovery's parts.
    pub recovery: Option<RecoveryParts>,
    /// Every earlier epoch's key, to wrap to the new Node (and the new desktop).
    pub earlier_keys: &'a [GroupKey],
    /// The history the finish message carried, when there is one; otherwise it is made here.
    pub history_keys: Option<HistoryKeys>,
}

/// The messages and the new desktop of a recovery.
pub struct RecoveryParts {
    pub recover: (Vec<u8>, [u8; 64]),
    pub finish: Option<(Vec<u8>, [u8; 64])>,
    /// The code's signature over the recover message, when the code is used.
    pub recovery_signature: Option<[u8; 64]>,
    pub new_desktop: PublicIdentity,
    pub new_desktop_name: String,
}

impl NodeChain {
    /// The current key and every earlier epoch's, wrapped to `to`.
    pub(super) fn history_for(
        &self,
        to: &PublicIdentity,
        earlier_keys: &[GroupKey],
    ) -> Result<(Wrapped, Vec<Wrapped>)> {
        if earlier_keys.len() != self.key.epoch as usize
            || earlier_keys
                .iter()
                .enumerate()
                .any(|(i, k)| k.epoch != i as u32)
        {
            return Err(SyncError::Protocol(
                "every earlier epoch's key is needed to add a device",
            ));
        }
        let key = wrap(&self.chain.group, &self.key, to)?;
        let earlier = earlier_keys
            .iter()
            .map(|k| wrap(&self.chain.group, k, to))
            .collect::<Result<Vec<_>>>()?;
        Ok((key, earlier))
    }

    /// Hands the role to a new Node, as the old Node (`old_node`). The new Node writes the
    /// `Rotate` that follows ([`NodeChain::rotate`]).
    pub fn handover(&mut self, old_node: &DeviceKeys, p: &HandoverParts<'_>) -> Result<Entry> {
        let (key, earlier) = self.history_for(&p.new_node, p.earlier_keys)?;
        let event = Event::Handover(Handover {
            new_node: b64::encode(&p.new_node.to_bytes()),
            old_holder: self.chain.st.holder.map(|d| d.to_hex()),
            holder: p.holder.to_hex(),
            based_on: self.chain.head_hash_text(),
            last_seq: p.last_seq,
            accepted_by_new: b64::encode(&p.accepted_by_new),
            target_statement: b64::encode(&p.target_statement),
            history_keys: HistoryKeys {
                epoch: self.key.epoch,
                key,
                earlier,
            },
        });
        self.push(old_node, event)
    }

    /// Takes the role, as the new Node (`new_node`): removes the old Node and its holder,
    /// rotates the key and carries the messages that justify it.
    pub fn takeover(&mut self, new_node: &DeviceKeys, p: &TakeoverParts<'_>) -> Result<Entry> {
        let st = &self.chain.st;
        let old_node = st.node.id();
        let old_holder = st.holder;
        let holder = p.holder;
        let mut removes = vec![RemoveBody {
            device: old_node.to_hex(),
            requested_by: holder.to_hex(),
            last_seq: p.old_node_last_seq,
        }];
        if let Some(h) =
            old_holder.filter(|h| st.members.get(h).is_some_and(|m| m.removed.is_none()))
        {
            removes.push(RemoveBody {
                device: h.to_hex(),
                requested_by: holder.to_hex(),
                last_seq: p.old_holder_last_seq,
            });
        }
        let history_keys = match &p.history_keys {
            Some(h) => h.clone(),
            None => {
                let (key, earlier) = self.history_for(&new_node.public(), p.earlier_keys)?;
                HistoryKeys {
                    epoch: self.key.epoch,
                    key,
                    earlier,
                }
            }
        };
        let mut adds = Vec::new();
        if let Some(r) = &p.recovery {
            let (key, earlier) = self.history_for(&r.new_desktop, p.earlier_keys)?;
            adds.push(AddBody {
                keys: b64::encode(&r.new_desktop.to_bytes()),
                name: r.new_desktop_name.clone(),
                kind: "desktop".to_owned(),
                approved_by: None,
                epoch: self.key.epoch,
                key,
                earlier,
            });
        }
        // The new key goes to the members that stay, the new Node and a recovery's desktop.
        let next = GroupKey::generate(self.key.epoch + 1)?;
        let mut keys = Vec::new();
        for m in st.members.values().filter(|m| {
            m.removed.is_none() && m.keys.id() != old_node && Some(m.keys.id()) != old_holder
        }) {
            keys.push(wrap(&self.chain.group, &next, &m.keys)?);
        }
        keys.push(wrap(&self.chain.group, &next, &new_node.public())?);
        if let Some(r) = &p.recovery {
            keys.push(wrap(&self.chain.group, &next, &r.new_desktop)?);
        }
        let message = |m: &(Vec<u8>, [u8; 64])| SignedMessage::new(&m.0, &m.1);
        let event = Event::Takeover(Box::new(Takeover {
            new_node: b64::encode(&new_node.public().to_bytes()),
            holder: holder.to_hex(),
            old_holder: old_holder.map(|d| d.to_hex()),
            based_on: self.chain.head_hash_text(),
            reason: p.reason.as_str().to_owned(),
            claim: p.claim.as_ref().map(message),
            approval: p.approval.as_ref().map(message),
            overrides: p.overrides.iter().map(|h| b64::encode(h)).collect(),
            removes,
            rotate: RotateBody {
                epoch: next.epoch,
                keys,
            },
            history_keys,
            adds,
            recover: p.recovery.as_ref().map(|r| message(&r.recover)),
            recover_finish: p
                .recovery
                .as_ref()
                .and_then(|r| r.finish.as_ref().map(message)),
            recovery_signature: p
                .recovery
                .as_ref()
                .and_then(|r| r.recovery_signature.map(|s| b64::encode(&s))),
        }));
        let entry = self.push(new_node, event)?;
        self.key = next;
        Ok(entry)
    }

    /// Replaces or revokes the recovery code's key, as the Node.
    pub fn set_recovery(
        &mut self,
        node: &DeviceKeys,
        recovery_key: Option<[u8; 32]>,
        proof: Option<RecoveryProof>,
    ) -> Result<Entry> {
        self.push(
            node,
            Event::SetRecovery(SetRecovery {
                recovery_key: recovery_key.map(|k| b64::encode(&k)),
                proof,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::{Change, Op, Vector};
    use crate::hlc::Hlc;
    use crate::membership::{EntryWire, read_wire};
    use serde_json::{Value, json};

    const SECOND: i64 = 1000;
    const HOURS_72: i64 = 72 * 60 * 60 * SECOND;

    fn keys() -> DeviceKeys {
        DeviceKeys::generate().unwrap()
    }

    /// A group of an old Node held by `laptop`, a second desktop, a phone, and a recovery
    /// code.
    struct World {
        node: DeviceKeys,
        laptop: DeviceKeys,
        work: DeviceKeys,
        phone: DeviceKeys,
        code: DeviceKeys,
        nc: NodeChain,
    }

    fn world() -> World {
        let node = keys();
        let laptop = keys();
        let work = keys();
        let phone = keys();
        let code = keys();
        let mut nc = NodeChain::create_with(
            &node,
            "Home Node",
            Some(laptop.id()),
            Some(code.public().ed25519),
        )
        .unwrap();
        for (k, name, kind) in [
            (&laptop, "Laptop", DeviceKind::Desktop),
            (&work, "Work laptop", DeviceKind::Desktop),
            (&phone, "Phone", DeviceKind::Phone),
        ] {
            nc.add(&node, &k.public(), name, kind, Some(node.id()), &[])
                .unwrap();
        }
        World {
            node,
            laptop,
            work,
            phone,
            code,
            nc,
        }
    }

    /// A group of one desktop and a phone, the desktop holding the Node.
    fn one_desktop() -> World {
        let node = keys();
        let laptop = keys();
        let phone = keys();
        let code = keys();
        let mut nc = NodeChain::create_with(
            &node,
            "Home Node",
            Some(laptop.id()),
            Some(code.public().ed25519),
        )
        .unwrap();
        for (k, name, kind) in [
            (&laptop, "Laptop", DeviceKind::Desktop),
            (&phone, "Phone", DeviceKind::Phone),
        ] {
            nc.add(&node, &k.public(), name, kind, Some(node.id()), &[])
                .unwrap();
        }
        World {
            node,
            work: keys(),
            laptop,
            phone,
            code,
            nc,
        }
    }

    impl World {
        fn chain(&self) -> Chain {
            self.nc.chain().clone()
        }

        /// The claimant's own copy of the chain and the group key, as a new Node would
        /// start from.
        fn copy(&self) -> NodeChain {
            NodeChain::from_parts(
                self.chain(),
                GroupKey::from_bytes(self.chain().epoch(), self.nc.key().bytes()),
            )
            .unwrap()
        }

        /// What a fresh device checks.
        fn check(&self, entries: &[Entry]) -> Result<Chain> {
            Chain::from_entries(entries, &self.node.public())
        }
    }

    fn hex16(n: u8) -> String {
        DeviceId([n; 16]).to_hex()
    }

    /// A signed message of kind `K`: the envelope for the Node of the chain plus `fields`.
    fn message<K: Kind>(
        signer: &DeviceKeys,
        chain: &Chain,
        nonce: u8,
        replaces: Option<u8>,
        fields: Value,
    ) -> (Vec<u8>, [u8; 64]) {
        let mut body = json!({
            "node": chain.node().id().to_hex(),
            "signer": signer.id().to_hex(),
            "signed_at": 1_000_000,
            "nonce": hex16(nonce),
            "replaces": replaces.map(hex16),
        });
        body.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        signed::sign::<K>(signer, &body).unwrap()
    }

    fn about(chain: &Chain, new: &PublicIdentity, claimant: DeviceId) -> Value {
        json!({
            "based_on": b64::encode(&chain.head().unwrap()),
            "term": chain.term() + 1,
            "new_node": b64::encode(&new.to_bytes()),
            "claimant": claimant.to_hex(),
            "old_holder": chain.holder().map(|d| d.to_hex()),
        })
    }

    fn with(mut base: Value, extra: Value) -> Value {
        base.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        base
    }

    /// A claim by `claimant`, and an approval by `approver` when there is one.
    fn takeover_parts(
        chain: &Chain,
        new: &DeviceKeys,
        claimant: &DeviceKeys,
        reason: Reason,
        approver: Option<&DeviceKeys>,
        overrides: Vec<[u8; 32]>,
    ) -> TakeoverParts<'static> {
        let claim = message::<Claim>(
            claimant,
            chain,
            1,
            None,
            with(
                about(chain, &new.public(), claimant.id()),
                json!({"reason": reason.as_str()}),
            ),
        );
        let approval = approver.map(|a| {
            message::<Approve>(
                a,
                chain,
                2,
                Some(1),
                with(
                    about(chain, &new.public(), claimant.id()),
                    json!({
                        "claim_hash": b64::encode(&message_hash(&claim.0, &claim.1)),
                        "overrides": overrides.iter().map(|h| b64::encode(h)).collect::<Vec<_>>(),
                    }),
                ),
            )
        });
        TakeoverParts {
            holder: claimant.id(),
            reason,
            claim: Some(claim),
            approval,
            overrides,
            old_node_last_seq: 3,
            old_holder_last_seq: 4,
            recovery: None,
            earlier_keys: &[],
            history_keys: None,
        }
    }

    fn lost(w: &World, new: &DeviceKeys) -> TakeoverParts<'static> {
        takeover_parts(
            &w.chain(),
            new,
            &w.work,
            Reason::Lost,
            Some(&w.phone),
            vec![],
        )
    }

    /// Re-signs `entry`'s takeover after `f` changed it, as the new Node `new`.
    fn tampered(new: &DeviceKeys, entry: &Entry, f: impl FnOnce(&mut Takeover)) -> Entry {
        let (mut wire, _) = read_wire(&entry.bytes).unwrap();
        let Event::Takeover(t) = &mut wire.event else {
            panic!("not a takeover");
        };
        f(t);
        let bytes = serde_json::to_vec(&wire).unwrap();
        Entry {
            signature: new.sign(&bytes),
            bytes,
        }
    }

    fn refused(chain: &Chain, entry: Entry) -> SyncError {
        let mut copy = chain.clone();
        let err = copy.append(entry).unwrap_err();
        assert_eq!(
            copy.entries().len(),
            chain.entries().len(),
            "a refused entry changed the chain"
        );
        err
    }

    fn protocol(e: SyncError) -> &'static str {
        match e {
            SyncError::Protocol(why) => why,
            other => panic!("expected a protocol refusal, got {other:?}"),
        }
    }

    fn change(chain: &Chain, author: &DeviceKeys, seq: u64) -> Change {
        let mut deps = Vector::default();
        deps.set(author.id(), seq - 1);
        Change {
            group: chain.group(),
            epoch: chain.epoch(),
            author: author.id(),
            seq,
            deps,
            hlc: Hlc::from_parts(1_000 + seq, 0),
            ops: vec![Op::Purge {
                collection: "chat".into(),
                id: "c".into(),
            }],
        }
    }

    // ---- Handover ----

    struct Move {
        new: DeviceKeys,
        nc: NodeChain,
    }

    fn handover_parts<'a>(
        w: &World,
        new: &DeviceKeys,
        target: &DeviceKeys,
        last_seq: u64,
    ) -> HandoverParts<'a> {
        let chain = w.chain();
        HandoverParts {
            new_node: new.public(),
            holder: target.id(),
            last_seq,
            target_statement: target.sign(&chain.target_statement_bytes(&new.public()).unwrap()),
            accepted_by_new: new.sign(
                &chain
                    .handover_accept_bytes(&new.public(), target.id(), last_seq)
                    .unwrap(),
            ),
            earlier_keys: &[],
        }
    }

    fn handed_over(w: &World) -> Move {
        let new = keys();
        let mut nc = w.copy();
        nc.handover(&w.node, &handover_parts(w, &new, &w.work, 5))
            .unwrap();
        Move { new, nc }
    }

    #[test]
    fn a_handover_moves_the_role_and_the_next_entry_leaves_the_old_node_out() {
        let w = world();
        let mut m = handed_over(&w);
        // Until the group key is rotated, nothing else is accepted.
        let rename =
            m.nc.sign(
                &m.new,
                Event::Rename {
                    device: w.phone.id().to_hex(),
                    name: "X".into(),
                },
            )
            .unwrap();
        assert!(protocol(refused(m.nc.chain(), rename)).contains("rotation"));
        m.nc.rotate(&m.new).unwrap();
        let chain = w.check(m.nc.chain().entries()).unwrap();
        assert_eq!(chain.term(), 1);
        assert_eq!(chain.node(), m.new.public());
        assert_eq!(chain.node_at(0), Some(w.node.public()));
        assert_eq!(chain.node_at(1), Some(m.new.public()));
        assert_eq!(chain.node_at(2), None);
        assert_eq!(chain.holder(), Some(w.work.id()));
        // The old Node identity stops counting after its last change, 5.
        assert!(chain.accepts(&change(&chain, &w.node, 5)).is_ok());
        assert!(matches!(
            chain.accepts(&change(&chain, &w.node, 6)),
            Err(SyncError::Removed)
        ));
        // The old holder stays a member; the new Node is a member.
        assert!(chain.member(w.laptop.id()).unwrap().removed.is_none());
        assert!(chain.member(m.new.id()).is_some());
        // Keys: the new Node has every epoch, the old Node has none from the rotation.
        assert_eq!(chain.epoch(), 1);
        assert!(chain.key_for(&m.new, 0).is_ok());
        assert!(chain.key_for(&m.new, 1).is_ok());
        assert!(chain.key_for(&w.work, 1).is_ok());
        assert!(chain.key_for(&w.node, 1).is_err());
    }

    #[test]
    fn after_a_handover_the_old_node_and_the_old_term_are_refused() {
        let w = world();
        let mut m = handed_over(&w);
        m.nc.rotate(&m.new).unwrap();
        let chain = w.check(m.nc.chain().entries()).unwrap();
        // The old Node's key signs an entry of the old term, as a thief with it might.
        let thief =
            NodeChain::from_parts(chain.clone(), GroupKey::from_bytes(1, m.nc.key().bytes()))
                .unwrap();
        let forged = thief
            .sign(
                &w.node,
                Event::Rename {
                    device: w.phone.id().to_hex(),
                    name: "Stolen".into(),
                },
            )
            .unwrap();
        assert!(matches!(refused(&chain, forged), SyncError::BadSignature));
        // The new Node naming an old term is refused too.
        let (mut wire, _) = read_wire(
            &thief
                .sign(
                    &m.new,
                    Event::Rename {
                        device: w.phone.id().to_hex(),
                        name: "Y".into(),
                    },
                )
                .unwrap()
                .bytes,
        )
        .unwrap();
        wire.term = 0;
        let bytes = serde_json::to_vec(&wire).unwrap();
        let old_term = Entry {
            signature: m.new.sign(&bytes),
            bytes,
        };
        assert!(protocol(refused(&chain, old_term)).contains("term"));
    }

    #[test]
    fn a_handover_needs_the_target_and_the_new_node_to_agree() {
        let w = world();
        let new = keys();
        let mut base = w.copy();
        let mut ok = handover_parts(&w, &new, &w.work, 5);
        // The target never signed: someone else's signature over the same bytes.
        let mut bad_target = handover_parts(&w, &new, &w.work, 5);
        bad_target.target_statement =
            keys().sign(&w.chain().target_statement_bytes(&new.public()).unwrap());
        assert!(matches!(
            base.handover(&w.node, &bad_target),
            Err(SyncError::BadSignature)
        ));
        // The new Node never accepted.
        let mut bad_accept = handover_parts(&w, &new, &w.work, 5);
        bad_accept.accepted_by_new = keys().sign(
            &w.chain()
                .handover_accept_bytes(&new.public(), w.work.id(), 5)
                .unwrap(),
        );
        assert!(matches!(
            base.handover(&w.node, &bad_accept),
            Err(SyncError::BadSignature)
        ));
        // A statement for another new Node, or another last_seq, doesn't carry over.
        let other = keys();
        ok.new_node = other.public();
        assert!(base.handover(&w.node, &ok).is_err());
        let mut other_seq = handover_parts(&w, &new, &w.work, 5);
        other_seq.last_seq = 6;
        assert!(base.handover(&w.node, &other_seq).is_err());
        // A phone can't be the target.
        let to_phone = handover_parts(&w, &new, &w.phone, 5);
        assert!(protocol(base.handover(&w.node, &to_phone).unwrap_err()).contains("desktop"));
        // A removed desktop can't be the target.
        let mut removed = w.copy();
        removed
            .remove(&w.node, w.work.id(), w.laptop.id(), 0)
            .unwrap();
        let to_removed = handover_parts(&w, &new, &w.work, 5);
        assert!(removed.handover(&w.node, &to_removed).is_err());
        // Only the old Node signs a handover.
        assert!(matches!(
            base.handover(&new, &handover_parts(&w, &new, &w.work, 5)),
            Err(SyncError::BadSignature)
        ));
        // Nothing above changed the chain.
        assert_eq!(base.chain().term(), 0);
        base.handover(&w.node, &handover_parts(&w, &new, &w.work, 5))
            .unwrap();
        assert_eq!(base.chain().term(), 1);
    }

    #[test]
    fn a_node_identity_serves_one_term_only() {
        let w = world();
        let mut m = handed_over(&w);
        m.nc.rotate(&m.new).unwrap();
        // Handing the role back to the retired Node identity is refused.
        let chain = m.nc.chain().clone();
        let mut again =
            NodeChain::from_parts(chain.clone(), GroupKey::from_bytes(1, m.nc.key().bytes()))
                .unwrap();
        let parts = HandoverParts {
            new_node: w.node.public(),
            holder: w.work.id(),
            last_seq: 0,
            target_statement: w
                .work
                .sign(&chain.target_statement_bytes(&w.node.public()).unwrap()),
            accepted_by_new: w.node.sign(
                &chain
                    .handover_accept_bytes(&w.node.public(), w.work.id(), 0)
                    .unwrap(),
            ),
            earlier_keys: &[GroupKey::from_bytes(0, &[0; 32])],
        };
        assert!(matches!(
            again.handover(&m.new, &parts),
            Err(SyncError::AlreadyPaired)
        ));
    }

    // ---- Takeover ----

    fn taken_over(w: &World, parts: &TakeoverParts<'_>, new: &DeviceKeys) -> (NodeChain, Entry) {
        let mut nc = w.copy();
        let entry = nc.takeover(new, parts).unwrap();
        (nc, entry)
    }

    #[test]
    fn a_takeover_removes_the_old_node_and_its_holder_and_rotates_the_key() {
        let w = world();
        let new = keys();
        let (nc, entry) = taken_over(&w, &lost(&w, &new), &new);
        let mut chain = w.chain();
        chain.append(entry.clone()).unwrap();
        assert_eq!(chain.term(), 1);
        assert_eq!(chain.node(), new.public());
        assert_eq!(chain.node_at(0), Some(w.node.public()));
        assert_eq!(chain.holder(), Some(w.work.id()));
        assert_eq!(chain.epoch(), 1);
        // The old Node and its holder are out, each after the last change named for it.
        assert!(chain.accepts(&change(&chain, &w.node, 3)).is_ok());
        assert!(chain.accepts(&change(&chain, &w.node, 4)).is_err());
        assert!(chain.accepts(&change(&chain, &w.laptop, 4)).is_ok());
        assert!(chain.accepts(&change(&chain, &w.laptop, 5)).is_err());
        // The new key goes to the members that stay and the new Node, never to the old two.
        let key = nc.key().bytes();
        for stays in [&w.work, &w.phone, &new] {
            assert_eq!(chain.key_for(stays, 1).unwrap().bytes(), key);
        }
        assert!(chain.key_for(&w.laptop, 1).is_err());
        assert!(chain.key_for(&w.node, 1).is_err());
        // The new Node got the earlier epoch too, to read the history.
        assert!(chain.key_for(&new, 0).is_ok());
        // A fresh device checks the whole chain and gets the same answer.
        let all = nc.chain().entries().to_vec();
        let fresh = w.check(&all).unwrap();
        assert_eq!(fresh.node(), new.public());
        assert_eq!(fresh.term(), 1);
    }

    #[test]
    fn an_unreachable_claim_without_an_approval_is_a_valid_entry() {
        // Whether it has waited 72 hours is the device's own first-seen check, not the chain's.
        let w = world();
        let new = keys();
        let parts = takeover_parts(&w.chain(), &new, &w.work, Reason::Unreachable, None, vec![]);
        let (_, entry) = taken_over(&w, &parts, &new);
        w.chain().append(entry).unwrap();
    }

    #[test]
    fn a_lost_claim_always_needs_an_approval() {
        let w = world();
        let new = keys();
        let parts = takeover_parts(&w.chain(), &new, &w.work, Reason::Lost, None, vec![]);
        let mut nc = w.copy();
        // The builder writes it; a device refuses it.
        let err = nc.takeover(&new, &parts).unwrap_err();
        assert!(protocol(err).contains("approval"));
    }

    #[test]
    fn a_takeover_with_any_other_removal_is_refused() {
        let w = world();
        let new = keys();
        let (_, entry) = taken_over(&w, &lost(&w, &new), &new);
        let chain = w.chain();
        let phone = w.phone.id().to_hex();
        // An extra removal.
        let extra = tampered(&new, &entry, |t| {
            t.removes.push(RemoveBody {
                device: phone.clone(),
                requested_by: t.holder.clone(),
                last_seq: 0,
            });
        });
        assert!(protocol(refused(&chain, extra)).contains("exactly the old Node"));
        // The old holder left in.
        let missing = tampered(&new, &entry, |t| {
            t.removes.pop();
        });
        assert!(protocol(refused(&chain, missing)).contains("exactly the old Node"));
        // A different device instead of the old holder.
        let swapped = tampered(&new, &entry, |t| t.removes[1].device = phone.clone());
        assert!(protocol(refused(&chain, swapped)).contains("exactly the old Node"));
        // Asked for by someone other than the claimant.
        let asked_by = tampered(&new, &entry, |t| t.removes[0].requested_by = phone.clone());
        assert!(protocol(refused(&chain, asked_by)).contains("claimant"));
        // A rotation that also wraps to the old holder, or leaves a member out.
        let laptop = w.laptop.public();
        let group = chain.group();
        let wrapped_to_old = tampered(&new, &entry, |t| {
            t.rotate
                .keys
                .push(wrap(&group, &GroupKey::from_bytes(1, &[7; 32]), &laptop).unwrap());
        });
        assert!(protocol(refused(&chain, wrapped_to_old)).contains("exactly the members"));
        let left_out = tampered(&new, &entry, |t| {
            t.rotate.keys.pop();
        });
        assert!(protocol(refused(&chain, left_out)).contains("exactly the members"));
        // The untouched entry is fine.
        w.chain().append(entry).unwrap();
    }

    #[test]
    fn a_takeover_is_only_valid_on_the_head_it_names() {
        let w = world();
        let new = keys();
        let (_, entry) = taken_over(&w, &lost(&w, &new), &new);
        // The group moved on: the phone was removed. The stale claim can't undo that.
        let mut moved = w.copy();
        moved
            .remove(&w.node, w.phone.id(), w.laptop.id(), 0)
            .unwrap();
        assert!(matches!(
            refused(moved.chain(), entry.clone()),
            SyncError::ForkedChain
        ));
        // The same claim, with the old `based_on` and the current `prev`, names a stale head.
        let stale = tampered(&new, &entry, |_| {});
        let (mut wire, _) = read_wire(&stale.bytes).unwrap();
        wire.prev = moved.chain().head_hash_text();
        wire.n = moved.chain().entries().len() as u64;
        let bytes = serde_json::to_vec(&wire).unwrap();
        let relinked = Entry {
            signature: new.sign(&bytes),
            bytes,
        };
        assert!(protocol(refused(moved.chain(), relinked)).contains("last"));
        // The removed phone stays removed.
        assert!(
            moved
                .chain()
                .member(w.phone.id())
                .unwrap()
                .removed
                .is_some()
        );
    }

    #[test]
    fn two_takeovers_from_one_head_fork_and_the_second_is_refused() {
        let w = world();
        let (a, b) = (keys(), keys());
        let (_, first) = taken_over(&w, &lost(&w, &a), &a);
        let (_, second) = taken_over(&w, &lost(&w, &b), &b);
        let mut chain = w.chain();
        chain.append(first.clone()).unwrap();
        assert!(matches!(chain.append(second), Err(SyncError::ForkedChain)));
        chain.append(first).unwrap();
    }

    #[test]
    fn what_the_old_node_signs_after_a_takeover_is_void() {
        let w = world();
        let new = keys();
        let (nc, entry) = taken_over(&w, &lost(&w, &new), &new);
        let chain = w.check(nc.chain().entries()).unwrap();
        // Signed by the old Node's key at the old term.
        let stale = NodeChain::from_parts(chain.clone(), GroupKey::from_bytes(1, nc.key().bytes()))
            .unwrap();
        let forged = stale
            .sign(
                &w.node,
                Event::Rename {
                    device: w.phone.id().to_hex(),
                    name: "Stolen".into(),
                },
            )
            .unwrap();
        assert!(matches!(refused(&chain, forged), SyncError::BadSignature));
        // And the takeover itself must be signed by the new Node, not the old one.
        let by_old = tampered(&w.node, &entry, |_| {});
        assert!(matches!(
            refused(&w.chain(), by_old),
            SyncError::BadSignature
        ));
    }

    #[test]
    fn the_claim_and_approval_must_say_what_the_entry_says() {
        let w = world();
        let new = keys();
        let other_new = keys();
        // A claim for a different new Node.
        let mut parts = lost(&w, &new);
        parts.claim =
            takeover_parts(&w.chain(), &other_new, &w.work, Reason::Lost, None, vec![]).claim;
        let mut nc = w.copy();
        assert!(protocol(nc.takeover(&new, &parts).unwrap_err()).contains("claim"));
        // A claim signed by someone other than the claimant.
        let mut by_other = lost(&w, &new);
        by_other.claim =
            takeover_parts(&w.chain(), &new, &w.laptop, Reason::Lost, None, vec![]).claim;
        assert!(protocol(w.copy().takeover(&new, &by_other).unwrap_err()).contains("claim"));
        // A claim signed by a phone.
        let by_phone = takeover_parts(
            &w.chain(),
            &new,
            &w.phone,
            Reason::Lost,
            Some(&w.laptop),
            vec![],
        );
        assert!(w.copy().takeover(&new, &by_phone).is_err());
        // The reason in the claim isn't the entry's.
        let mut reason = lost(&w, &new);
        reason.reason = Reason::Unreachable;
        assert!(protocol(w.copy().takeover(&new, &reason).unwrap_err()).contains("claim"));
        // An approval for another claim.
        let mut other_claim = lost(&w, &new);
        other_claim.approval = takeover_parts(
            &w.chain(),
            &new,
            &w.work,
            Reason::Unreachable,
            Some(&w.phone),
            vec![],
        )
        .approval;
        assert!(protocol(w.copy().takeover(&new, &other_claim).unwrap_err()).contains("approval"));
        // The claimant approving its own claim, and the old holder approving its own removal.
        for approver in [&w.work, &w.laptop] {
            let own = takeover_parts(
                &w.chain(),
                &new,
                &w.work,
                Reason::Lost,
                Some(approver),
                vec![],
            );
            assert!(protocol(w.copy().takeover(&new, &own).unwrap_err()).contains("other than"));
        }
        // A removed device's approval.
        let mut with_removed = w.copy();
        with_removed
            .remove(&w.node, w.phone.id(), w.laptop.id(), 0)
            .unwrap();
        let removed_approver = takeover_parts(
            with_removed.chain(),
            &new,
            &w.work,
            Reason::Lost,
            Some(&w.phone),
            vec![],
        );
        assert!(with_removed.takeover(&new, &removed_approver).is_err());
    }

    #[test]
    fn stops_are_only_overridden_by_an_approval_that_lists_them() {
        let w = world();
        let new = keys();
        let stop = [9u8; 32];
        // The approval lists it: fine.
        let listed = takeover_parts(
            &w.chain(),
            &new,
            &w.work,
            Reason::Lost,
            Some(&w.phone),
            vec![stop],
        );
        let (_, entry) = taken_over(&w, &listed, &new);
        w.chain().append(entry.clone()).unwrap();
        // The entry names a stop the approval doesn't list.
        let unlisted = tampered(&new, &entry, |t| t.overrides.push(b64::encode(&[8u8; 32])));
        assert!(protocol(refused(&w.chain(), unlisted)).contains("list"));
        // Stops with no approval at all.
        let mut no_approval =
            takeover_parts(&w.chain(), &new, &w.work, Reason::Unreachable, None, vec![]);
        no_approval.overrides = vec![stop];
        assert!(protocol(w.copy().takeover(&new, &no_approval).unwrap_err()).contains("stops"));
    }

    #[test]
    fn a_claimant_is_never_the_node_it_replaces() {
        let w = world();
        let new = keys();
        // The old holder claiming to replace itself.
        let parts = takeover_parts(
            &w.chain(),
            &new,
            &w.laptop,
            Reason::Lost,
            Some(&w.phone),
            vec![],
        );
        assert!(protocol(w.copy().takeover(&new, &parts).unwrap_err()).contains("claimant"));
    }

    // ---- Recovery from the phone ----

    /// The recover message by the phone for `nn` and `nd`, and what the phone adds.
    fn recovery(
        w: &World,
        nn: &DeviceKeys,
        nd: &DeviceKeys,
        finish: bool,
        code: Option<&DeviceKeys>,
    ) -> TakeoverParts<'static> {
        let chain = w.chain();
        let recover = message::<Recover>(
            &w.phone,
            &chain,
            1,
            None,
            json!({
                "based_on": b64::encode(&chain.head().unwrap()),
                "term": chain.term() + 1,
                "new_node": b64::encode(&nn.public().to_bytes()),
                "new_device": b64::encode(&nd.public().to_bytes()),
                "old_holder": chain.holder().map(|d| d.to_hex()),
            }),
        );
        let nc = w.copy();
        let (key, earlier) = nc.history_for(&nn.public(), &[]).unwrap();
        let history = HistoryKeys {
            epoch: 0,
            key,
            earlier,
        };
        let finish = finish.then(|| {
            message::<RecoverFinish>(
                &w.phone,
                &chain,
                2,
                Some(1),
                json!({
                    "recovery_hash": b64::encode(&message_hash(&recover.0, &recover.1)),
                    "history_keys": serde_json::to_value(&history).unwrap(),
                }),
            )
        });
        let recovery_signature = code.map(|c| {
            let mut over = recover.0.clone();
            over.extend_from_slice(&recover.1);
            c.sign(&over)
        });
        TakeoverParts {
            holder: nd.id(),
            reason: Reason::Recovery,
            claim: None,
            approval: None,
            overrides: vec![],
            old_node_last_seq: 1,
            old_holder_last_seq: 2,
            recovery: Some(RecoveryParts {
                recover,
                finish,
                recovery_signature,
                new_desktop: nd.public(),
                new_desktop_name: "New laptop".into(),
            }),
            earlier_keys: &[],
            history_keys: Some(history),
        }
    }

    #[test]
    fn a_phone_recovers_the_node_onto_a_new_desktop_after_the_wait() {
        let w = one_desktop();
        let (nn, nd) = (keys(), keys());
        let parts = recovery(&w, &nn, &nd, true, None);
        let (nc, entry) = taken_over(&w, &parts, &nn);
        let mut chain = w.chain();
        chain.append(entry).unwrap();
        assert_eq!(chain.term(), 1);
        assert_eq!(chain.holder(), Some(nd.id()));
        assert_eq!(chain.node(), nn.public());
        // The lost desktop and the old Node are out; the phone, the new Node and the new
        // desktop are in, and all three get the new key.
        assert!(chain.member(w.laptop.id()).unwrap().removed.is_some());
        assert!(chain.member(w.node.id()).unwrap().removed.is_some());
        for stays in [&w.phone, &nn, &nd] {
            assert_eq!(chain.key_for(stays, 1).unwrap().bytes(), nc.key().bytes());
        }
        assert!(chain.key_for(&nd, 0).is_ok());
        assert!(chain.key_for(&w.laptop, 1).is_err());
        // The code wasn't used, so the group still has it.
        assert_eq!(chain.recovery_key(), Some(w.code.public().ed25519));
    }

    #[test]
    fn using_the_recovery_code_skips_the_finish_message_and_consumes_the_code() {
        let w = one_desktop();
        let (nn, nd) = (keys(), keys());
        let parts = recovery(&w, &nn, &nd, false, Some(&w.code));
        let (_, entry) = taken_over(&w, &parts, &nn);
        let mut chain = w.chain();
        chain.append(entry.clone()).unwrap();
        assert_eq!(chain.recovery_key(), None);
        assert_eq!(chain.holder(), Some(nd.id()));
        // The same entry can't be used with the wrong code, with no code in the group, or
        // alongside a finish message.
        let wrong = recovery(&w, &nn, &nd, false, Some(&keys()));
        assert!(matches!(
            w.copy().takeover(&nn, &wrong),
            Err(SyncError::BadSignature)
        ));
        let both = recovery(&w, &nn, &nd, true, Some(&w.code));
        assert!(protocol(w.copy().takeover(&nn, &both).unwrap_err()).contains("not both"));
        let neither = recovery(&w, &nn, &nd, false, None);
        assert!(protocol(w.copy().takeover(&nn, &neither).unwrap_err()).contains("not both"));
        // A group with no code refuses a code signature.
        let mut no_code = w.copy();
        no_code
            .set_recovery(
                &w.node,
                None,
                Some(RecoveryProof::Code {
                    signature: b64::encode(
                        &w.code
                            .sign(&no_code.chain().recovery_set_statement(None).unwrap()),
                    ),
                }),
            )
            .unwrap();
        let w2 = World {
            nc: no_code,
            node: w.node,
            laptop: w.laptop,
            work: w.work,
            phone: w.phone,
            code: w.code,
        };
        let by_code = recovery(&w2, &nn, &nd, false, Some(&w2.code));
        assert!(protocol(w2.copy().takeover(&nn, &by_code).unwrap_err()).contains("no recovery"));
    }

    #[test]
    fn a_recovery_must_match_its_messages() {
        let w = one_desktop();
        let (nn, nd) = (keys(), keys());
        let ok = recovery(&w, &nn, &nd, true, None);
        let (_, entry) = taken_over(&w, &ok, &nn);
        let chain = w.chain();
        // The added desktop isn't the one in the recover message.
        let other = keys().public();
        let wrong_desktop = tampered(&nn, &entry, |t| {
            t.adds[0].keys = b64::encode(&other.to_bytes());
        });
        assert!(protocol(refused(&chain, wrong_desktop)).contains("recover message"));
        // No add, or two.
        let no_add = tampered(&nn, &entry, |t| t.adds.clear());
        assert!(protocol(refused(&chain, no_add)).contains("exactly one"));
        let two = tampered(&nn, &entry, |t| {
            let a = t.adds[0].clone();
            t.adds.push(a);
        });
        assert!(protocol(refused(&chain, two)).contains("exactly one"));
        // History other than the finish message's.
        let other_history = tampered(&nn, &entry, |t| {
            t.history_keys.earlier.push(t.history_keys.key.clone());
        });
        assert!(protocol(refused(&chain, other_history)).contains("finish message"));
        // A claim in a recovery, and recover messages in a claim.
        let with_claim = tampered(&nn, &entry, |t| {
            t.claim = t.recover.clone();
        });
        assert!(protocol(refused(&chain, with_claim)).contains("no claim"));
        let (w2, nn2) = (world(), keys());
        let (_, lost_entry) = taken_over(&w2, &lost(&w2, &nn2), &nn2);
        let with_recover = tampered(&nn2, &lost_entry, |t| {
            t.recover = Some(SignedMessage::new(b"x", &[0; 64]))
        });
        assert!(protocol(refused(&w2.chain(), with_recover)).contains("only a recovery"));
        // The recover message signed by the computer being replaced.
        let signed_by_old = {
            let chain = w.chain();
            let recover = message::<Recover>(
                &w.laptop,
                &chain,
                1,
                None,
                json!({
                    "based_on": b64::encode(&chain.head().unwrap()),
                    "term": 1,
                    "new_node": b64::encode(&nn.public().to_bytes()),
                    "new_device": b64::encode(&nd.public().to_bytes()),
                    "old_holder": chain.holder().map(|d| d.to_hex()),
                }),
            );
            let mut parts = recovery(&w, &nn, &nd, false, Some(&w.code));
            let mut over = recover.0.clone();
            over.extend_from_slice(&recover.1);
            let r = parts.recovery.as_mut().unwrap();
            r.recovery_signature = Some(w.code.sign(&over));
            r.recover = recover;
            parts
        };
        assert!(protocol(w.copy().takeover(&nn, &signed_by_old).unwrap_err()).contains("replaces"));
        // A finish message that answers another recover message.
        let mut wrong_finish = recovery(&w, &nn, &nd, true, None);
        let other_recover = recovery(&w, &nn, &nd, true, None);
        let r = wrong_finish.recovery.as_mut().unwrap();
        r.finish = other_recover.recovery.unwrap().finish.map(|f| {
            // Same text, but a different nonce and so a different hash.
            let _ = &f;
            message::<RecoverFinish>(
                &w.phone,
                &w.chain(),
                7,
                Some(9),
                json!({
                    "recovery_hash": b64::encode(&[1u8; 32]),
                    "history_keys": serde_json::to_value(wrong_finish.history_keys.as_ref().unwrap()).unwrap(),
                }),
            )
        });
        assert!(protocol(w.copy().takeover(&nn, &wrong_finish).unwrap_err()).contains("finish"));
    }

    // ---- SetRecovery ----

    #[test]
    fn the_first_code_needs_no_proof_and_a_later_one_needs_the_old_code_or_the_wait() {
        let node = keys();
        let mut nc = NodeChain::create(&node, "Home Node").unwrap();
        let phone = keys();
        nc.add(
            &node,
            &phone.public(),
            "Phone",
            DeviceKind::Phone,
            None,
            &[],
        )
        .unwrap();
        let (c1, c2, c3) = (keys(), keys(), keys());
        // No code yet: the Node writes the first, and a proof for a code that isn't there
        // is refused.
        assert_eq!(nc.chain().recovery_key(), None);
        let bogus = Some(RecoveryProof::Code {
            signature: b64::encode(&[0u8; 64]),
        });
        assert!(
            protocol(
                nc.set_recovery(&node, Some(c1.public().ed25519), bogus)
                    .unwrap_err()
            )
            .contains("no recovery code")
        );
        nc.set_recovery(&node, Some(c1.public().ed25519), None)
            .unwrap();
        assert_eq!(nc.chain().recovery_key(), Some(c1.public().ed25519));
        // Replacing it without proof, as a thief with only the Node's key would.
        assert!(
            protocol(
                nc.set_recovery(&node, Some(c2.public().ed25519), None)
                    .unwrap_err()
            )
            .contains("needs the old code")
        );
        // With the wrong code's signature.
        let statement = nc
            .chain()
            .recovery_set_statement(Some(c2.public().ed25519))
            .unwrap();
        let wrong = RecoveryProof::Code {
            signature: b64::encode(&c3.sign(&statement)),
        };
        assert!(matches!(
            nc.set_recovery(&node, Some(c2.public().ed25519), Some(wrong)),
            Err(SyncError::BadSignature)
        ));
        // With the old code's signature.
        let right = RecoveryProof::Code {
            signature: b64::encode(&c1.sign(&statement)),
        };
        nc.set_recovery(&node, Some(c2.public().ed25519), Some(right.clone()))
            .unwrap();
        assert_eq!(nc.chain().recovery_key(), Some(c2.public().ed25519));
        // The same signature again doesn't work: the code and the head both changed.
        assert!(
            nc.set_recovery(&node, Some(c2.public().ed25519), Some(right))
                .is_err()
        );
        // Revoking needs the current code too.
        let revoke = nc.chain().recovery_set_statement(None).unwrap();
        nc.set_recovery(
            &node,
            None,
            Some(RecoveryProof::Code {
                signature: b64::encode(&c2.sign(&revoke)),
            }),
        )
        .unwrap();
        assert_eq!(nc.chain().recovery_key(), None);
        // And the chain is the same for a device that checks it fresh.
        let fresh = Chain::from_entries(nc.chain().entries(), &node.public()).unwrap();
        assert_eq!(fresh.recovery_key(), None);
    }

    #[test]
    fn without_the_code_a_change_waits_72_hours_and_a_member_confirms_it() {
        let node = keys();
        let phone = keys();
        let c1 = keys();
        let mut nc =
            NodeChain::create_with(&node, "Home", None, Some(c1.public().ed25519)).unwrap();
        nc.add(
            &node,
            &phone.public(),
            "Phone",
            DeviceKind::Phone,
            None,
            &[],
        )
        .unwrap();
        let new = Some(keys().public().ed25519);
        let confirm = |nc: &NodeChain, who: &DeviceKeys, proposed: i64, confirmed: i64| {
            let bytes = nc
                .chain()
                .recovery_confirm_statement(new, proposed, confirmed)
                .unwrap();
            RecoveryProof::Waited {
                proposed_at: proposed,
                confirmed_by: who.id().to_hex(),
                confirmed_at: confirmed,
                signature: b64::encode(&who.sign(&bytes)),
            }
        };
        // Confirmed too soon.
        let soon = confirm(&nc, &phone, 1_000, 1_000 + HOURS_72 - 1);
        assert!(protocol(nc.set_recovery(&node, new, Some(soon)).unwrap_err()).contains("72"));
        // Confirmed by a device that isn't a member.
        let stranger = confirm(&nc, &keys(), 1_000, 1_000 + HOURS_72);
        assert!(nc.set_recovery(&node, new, Some(stranger)).is_err());
        // Confirmed by the Node's own key: it isn't a member's device key of a kind that may.
        let by_node = confirm(&nc, &node, 1_000, 1_000 + HOURS_72);
        assert!(nc.set_recovery(&node, new, Some(by_node)).is_err());
        // Confirmed after 72 hours by the phone.
        let ok = confirm(&nc, &phone, 1_000, 1_000 + HOURS_72);
        nc.set_recovery(&node, new, Some(ok)).unwrap();
        assert_eq!(nc.chain().recovery_key(), new);
    }

    // ---- Review fixes ----

    #[test]
    fn the_computer_that_holds_the_node_cant_be_removed_so_a_takeover_stays_possible() {
        let w = world();
        let mut nc = w.copy();
        let err = nc
            .remove(&w.node, w.laptop.id(), w.work.id(), u64::MAX)
            .unwrap_err();
        assert!(protocol(err).contains("hand the Node over"));
        // A group whose `Create` names a holder that was never added can still be taken over.
        let node = keys();
        let ghost = keys();
        let (work, phone) = (keys(), keys());
        let mut nc = NodeChain::create_with(&node, "Home", Some(ghost.id()), None).unwrap();
        for (k, kind) in [(&work, DeviceKind::Desktop), (&phone, DeviceKind::Phone)] {
            nc.add(&node, &k.public(), "D", kind, None, &[]).unwrap();
        }
        let chain = nc.chain().clone();
        let new = keys();
        let claim = message::<Claim>(
            &work,
            &chain,
            1,
            None,
            with(
                about(&chain, &new.public(), work.id()),
                json!({"reason": "unreachable"}),
            ),
        );
        let mut mine =
            NodeChain::from_parts(chain.clone(), GroupKey::from_bytes(0, nc.key().bytes()))
                .unwrap();
        let entry = mine.takeover(
            &new,
            &TakeoverParts {
                holder: work.id(),
                reason: Reason::Unreachable,
                claim: Some(claim),
                approval: None,
                overrides: vec![],
                old_node_last_seq: 0,
                old_holder_last_seq: 0,
                recovery: None,
                earlier_keys: &[],
                history_keys: None,
            },
        );
        // Only the old Node is removed: the ghost has nothing to remove.
        let entry = entry.unwrap();
        let mut chain = chain;
        chain.append(entry).unwrap();
        assert_eq!(chain.term(), 1);
    }

    #[test]
    fn the_holder_of_the_node_cant_confirm_a_change_of_the_recovery_code() {
        let w = world();
        let mut nc = w.copy();
        let new = Some(keys().public().ed25519);
        let (proposed, confirmed) = (1_000, 1_000 + HOURS_72);
        let bytes = nc
            .chain()
            .recovery_confirm_statement(new, proposed, confirmed)
            .unwrap();
        for who in [&w.laptop, &w.node] {
            let proof = RecoveryProof::Waited {
                proposed_at: proposed,
                confirmed_by: who.id().to_hex(),
                confirmed_at: confirmed,
                signature: b64::encode(&who.sign(&bytes)),
            };
            assert!(
                protocol(nc.set_recovery(&w.node, new, Some(proof)).unwrap_err())
                    .contains("holder")
            );
        }
        // Another desktop can.
        let proof = RecoveryProof::Waited {
            proposed_at: proposed,
            confirmed_by: w.work.id().to_hex(),
            confirmed_at: confirmed,
            signature: b64::encode(&w.work.sign(&bytes)),
        };
        nc.set_recovery(&w.node, new, Some(proof)).unwrap();
    }

    #[test]
    fn an_entry_from_an_earlier_term_sent_again_is_a_no_op() {
        let w = world();
        let new = keys();
        let (nc, _) = taken_over(&w, &lost(&w, &new), &new);
        let mut chain = nc.chain().clone();
        // Entry 0 and the adds were signed by the old Node, now long retired.
        for e in nc.chain().entries().to_vec() {
            chain.append(e).unwrap();
        }
    }

    #[test]
    fn junk_at_a_held_position_is_refused_as_junk_and_only_a_real_fork_stops_the_device() {
        let w = world();
        let new = keys();
        let (nc, entry) = taken_over(&w, &lost(&w, &new), &new);
        let chain = nc.chain().clone();
        // A Takeover signed by a fresh key, at the place the real one holds.
        let junk_key = keys();
        let junk = tampered(&junk_key, &entry, |t| {
            t.new_node = b64::encode(&junk_key.public().to_bytes());
        });
        let err = refused(&chain, junk);
        assert!(
            !matches!(err, SyncError::ForkedChain),
            "junk must not stop the device: {err:?}"
        );
        // The same, changed in a field the new Node signed over but not re-signed by it.
        let altered = tampered(&junk_key, &entry, |t| t.reason = "unreachable".into());
        assert!(!matches!(refused(&chain, altered), SyncError::ForkedChain));
        // An entry that doesn't even follow the one before is junk too.
        let mut unlinked = entry.clone();
        let (mut wire, _) = read_wire(&entry.bytes).unwrap();
        wire.prev = b64::encode(&[1u8; 32]);
        unlinked.bytes = serde_json::to_vec(&wire).unwrap();
        unlinked.signature = new.sign(&unlinked.bytes);
        assert!(!matches!(refused(&chain, unlinked), SyncError::ForkedChain));
        // A second takeover that is complete and valid on the same head is a real fork.
        let other = keys();
        let (_, second) = taken_over(&w, &lost(&w, &other), &other);
        assert!(matches!(refused(&chain, second), SyncError::ForkedChain));
    }

    #[test]
    fn a_lost_new_node_before_it_rotates_doesnt_brick_the_group() {
        let w = world();
        let m = handed_over(&w);
        // The new Node never wrote its `Rotate`. The laptop claims the role, with the
        // phone's approval; the handover's target (the work laptop) is the holder it replaces.
        let chain = m.nc.chain().clone();
        assert_eq!(chain.holder(), Some(w.work.id()));
        let new2 = keys();
        let parts = takeover_parts(
            &chain,
            &new2,
            &w.laptop,
            Reason::Lost,
            Some(&w.phone),
            vec![],
        );
        let mut mine =
            NodeChain::from_parts(chain.clone(), GroupKey::from_bytes(0, m.nc.key().bytes()))
                .unwrap();
        let entry = mine.takeover(&new2, &parts).unwrap();
        let mut after = chain;
        after.append(entry).unwrap();
        assert_eq!(after.term(), 2);
        assert_eq!(after.node(), new2.public());
        assert_eq!(after.epoch(), 1);
        // Nothing else was allowed in between, though.
        let again = m.nc;
        let rename = again
            .sign(
                &m.new,
                Event::Rename {
                    device: w.phone.id().to_hex(),
                    name: "X".into(),
                },
            )
            .unwrap();
        assert!(protocol(refused(again.chain(), rename)).contains("rotation"));
        // Neither the retired Node identity nor the lost new Node reads the new key.
        assert!(after.key_for(&w.node, 1).is_err());
        assert!(after.key_for(&m.new, 1).is_err());
        assert!(after.key_for(&w.laptop, 1).is_ok());
    }

    #[test]
    fn a_split_brain_with_the_old_node_is_reported_as_a_fork() {
        let w = world();
        // The old Node hands over, and also signs a different entry on the same head.
        let mut moved = w.copy();
        let new = keys();
        moved
            .handover(&w.node, &handover_parts(&w, &new, &w.work, 5))
            .unwrap();
        let split = w
            .copy()
            .sign(
                &w.node,
                Event::Rename {
                    device: w.phone.id().to_hex(),
                    name: "Other branch".into(),
                },
            )
            .unwrap();
        let mut chain = moved.chain().clone();
        assert!(matches!(
            chain.append(split.clone()),
            Err(SyncError::ForkedChain)
        ));
        // The same split signed by a key that was never a Node is just a bad signature.
        let (mut wire, _) = read_wire(&split.bytes).unwrap();
        wire.n = split_n(&split);
        let bytes = serde_json::to_vec(&wire).unwrap();
        let forged = Entry {
            signature: keys().sign(&bytes),
            bytes,
        };
        assert!(matches!(chain.append(forged), Err(SyncError::BadSignature)));
    }

    fn split_n(e: &Entry) -> u64 {
        let (wire, _) = read_wire(&e.bytes).unwrap();
        wire.n
    }

    // ---- Versions ----

    fn legacy_entry(node: &DeviceKeys, n: u64, prev: &str, event: Value) -> Entry {
        let bytes =
            serde_json::to_vec(&json!({"v": 1, "n": n, "prev": prev, "event": event})).unwrap();
        Entry {
            signature: node.sign(&bytes),
            bytes,
        }
    }

    #[test]
    fn version_1_entries_are_read_as_term_0_and_new_entries_are_version_2() {
        let node = keys();
        let group = b64::encode(&[7u8; 16]);
        let create = legacy_entry(
            &node,
            0,
            "",
            json!({"event": "create", "group": group,
                   "node": b64::encode(&node.public().to_bytes()), "name": "Old"}),
        );
        let chain = Chain::from_entries(std::slice::from_ref(&create), &node.public()).unwrap();
        assert_eq!(chain.term(), 0);
        assert_eq!(chain.holder(), None);
        assert_eq!(chain.recovery_key(), None);
        // The Node keeps writing: its entries are version 2, which a version 1 device
        // refuses because it only knows `v: 1`.
        let mut nc = NodeChain::from_parts(chain, GroupKey::generate(0).unwrap()).unwrap();
        let phone = keys();
        let add = nc
            .add(
                &node,
                &phone.public(),
                "Phone",
                DeviceKind::Phone,
                None,
                &[],
            )
            .unwrap();
        let wire: Value = serde_json::from_slice(&add.bytes).unwrap();
        assert_eq!(wire["v"], 2);
        assert_eq!(wire["term"], 0);
        // A version 1 entry can't follow a version 2 one, can't carry a term, and has no
        // handover, takeover or recovery change.
        let head = nc.chain().head_hash_text();
        let late = legacy_entry(
            &node,
            2,
            &head,
            json!({"event": "rename", "device": phone.id().to_hex(), "name": "X"}),
        );
        assert!(refused(nc.chain(), late).to_string().contains("version 1"));
        let with_term = {
            let bytes = serde_json::to_vec(&json!({"v": 1, "n": 0, "prev": "", "term": 0,
                "event": {"event": "create", "group": b64::encode(&[7u8; 16]),
                "node": b64::encode(&node.public().to_bytes()), "name": "Old"}}))
            .unwrap();
            Entry {
                signature: node.sign(&bytes),
                bytes,
            }
        };
        assert!(Chain::from_entries(&[with_term], &node.public()).is_err());
        let set_recovery = legacy_entry(
            &node,
            1,
            &b64::encode(&create.hash()),
            json!({"event": "set_recovery", "recovery_key": null, "proof": null}),
        );
        let only_create = Chain::from_entries(&[create], &node.public()).unwrap();
        assert!(
            refused(&only_create, set_recovery)
                .to_string()
                .contains("version 1")
        );
    }

    #[test]
    fn a_new_chain_says_its_version_and_term_in_every_entry() {
        let w = world();
        for e in w.nc.chain().entries() {
            let wire: Value = serde_json::from_slice(&e.bytes).unwrap();
            assert_eq!(wire["v"], 2);
            assert_eq!(wire["term"], 0);
        }
        let (wire, legacy) = read_wire(&w.nc.chain().entries()[0].bytes).unwrap();
        assert!(!legacy);
        assert!(matches!(
            wire,
            EntryWire {
                event: Event::Create {
                    holder: Some(_),
                    recovery_key: Some(_),
                    ..
                },
                ..
            }
        ));
    }
}
