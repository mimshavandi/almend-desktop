//! Issuing keys, their certificates, and withdrawals (ADR-0041 §2, §3).
//!
//! A root key (in [`TRUSTED`](crate::TRUSTED), kept offline) certifies a short-lived issuing
//! key that lives on the licence service. Licences in format 2 carry that certificate, and
//! [`verify`](crate::verify) checks the chain. Withdrawals (a refund, a replacement) are signed
//! by an issuing key for its own licences only; key revocations by a root only.
//!
//! # The certificate
//!
//! ```json
//! {
//!   "format": 1,
//!   "root": "2026-1",
//!   "body": {
//!     "ed25519": "<64 hex digits>",
//!     "id": "svc-2027-01",
//!     "kinds": { "pro": 32832000, "trial": 1209600 },
//!     "may_withdraw": true,
//!     "not_after": 1806537600,
//!     "not_before": 1798761600
//!   },
//!   "signature": "<128 hex digits>"
//! }
//! ```
//!
//! # The withdrawal list
//!
//! ```json
//! {
//!   "format": 1,
//!   "revocations": [{ "root": "2026-1", "body": { "issued_at": 0, "revoked_keys": ["svc-…"] }, "signature": "…" }],
//!   "withdrawals": [{ "cert": { … }, "body": { "issued_at": 0, "key": "svc-…", "withdrawn": ["P-…"] }, "signature": "…" }]
//! }
//! ```

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Kind, Licence, LicenceError, PublicKey, canonical, hex};

/// Signed in front of a certificate's canonical body.
pub const CERT_LABEL: &[u8] = b"almend-licence-cert/1\n";

/// Signed in front of a withdrawal's canonical body.
pub const WITHDRAW_LABEL: &[u8] = b"almend-licence-withdraw/1\n";

/// Signed in front of a key revocation's canonical body.
pub const REVOKE_LABEL: &[u8] = b"almend-licence-revoke/1\n";

/// The longest an issuing key's certificate may run: 90 days.
pub const MAX_CERT_SECS: i64 = 90 * 86_400;

/// The longest trial an issuing key may sign: 14 days.
pub const MAX_TRIAL_SECS: i64 = 14 * 86_400;

/// The longest paid licence an issuing key may sign: a year, 14 days' grace and a day's slack.
pub const MAX_PRO_SECS: i64 = 380 * 86_400;

/// A withdrawal list is small; anything larger is refused.
pub const MAX_LIST_BYTES: usize = 256 * 1024;

/// Issuing keys this build refuses, whatever list a device has. Empty until a key leaks.
pub const REVOKED_KEYS: &[&str] = &[];

/// What a certificate says about an issuing key, as it is signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertBody {
    /// The name licences give in `key`.
    pub id: String,
    /// The issuing key's Ed25519 public key, 64 hex digits.
    pub ed25519: String,
    /// When it may start signing, Unix seconds.
    pub not_before: i64,
    /// When it must stop signing, Unix seconds.
    pub not_after: i64,
    /// Each kind it may sign, with the longest licence of that kind, in seconds.
    pub kinds: BTreeMap<Kind, i64>,
    /// Whether it may sign withdrawals of its own licences.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub may_withdraw: bool,
}

/// An issuing key whose certificate checked out with a trusted root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuingKey {
    /// The id of the root that certified it.
    pub root: String,
    pub id: String,
    pub ed25519: [u8; 32],
    pub not_before: i64,
    pub not_after: i64,
    pub kinds: BTreeMap<Kind, i64>,
    pub may_withdraw: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CertEnvelope {
    format: u32,
    root: String,
    body: Value,
    signature: String,
}

fn cert_error(what: &str) -> LicenceError {
    LicenceError::Certificate(what.to_owned())
}

/// Checks `signature` (hex) over `label` and the canonical `value` with `key`.
pub(crate) fn check_signature(
    label: &[u8],
    value: &Value,
    signature: &str,
    key: &[u8; 32],
) -> Result<(), LicenceError> {
    let signature = hex(signature).ok_or(LicenceError::Signature)?;
    if signature.len() != 64 {
        return Err(LicenceError::Signature);
    }
    let mut signed = label.to_vec();
    canonical(value, &mut signed)?;
    aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ED25519, key)
        .verify(&signed, &signature)
        .map_err(|_| LicenceError::Signature)
}

fn validate_cert(body: &CertBody) -> Result<[u8; 32], LicenceError> {
    if body.id.trim().is_empty() {
        return Err(cert_error("no key id"));
    }
    let key: [u8; 32] = hex(&body.ed25519)
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| cert_error("not an Ed25519 public key"))?;
    if body.not_after <= body.not_before {
        return Err(cert_error("it ends before it starts"));
    }
    if body.not_after.saturating_sub(body.not_before) > MAX_CERT_SECS {
        return Err(cert_error("it runs longer than 90 days"));
    }
    if body.kinds.is_empty() && !body.may_withdraw {
        return Err(cert_error("it allows nothing"));
    }
    for (kind, cap) in &body.kinds {
        let max = match kind {
            Kind::Trial => MAX_TRIAL_SECS,
            Kind::Pro => MAX_PRO_SECS,
            Kind::Founding | Kind::Alpha => {
                return Err(cert_error(
                    "an issuing key can't sign founding or alpha licences",
                ));
            }
        };
        if *cap <= 0 || *cap > max {
            return Err(cert_error(
                "a licence length outside what an issuing key may sign",
            ));
        }
    }
    Ok(key)
}

/// The bytes a root signs to certify `body`: [`CERT_LABEL`] and the canonical body.
pub fn cert_signing_bytes(body: &CertBody) -> Result<Vec<u8>, LicenceError> {
    validate_cert(body)?;
    let value = serde_json::to_value(body).map_err(|e| cert_error(&format!("{e}")))?;
    let mut out = CERT_LABEL.to_vec();
    canonical(&value, &mut out)?;
    Ok(out)
}

/// The certificate for `body`, signed by root `root` with `signature` over
/// [`cert_signing_bytes`]. For the signing tool.
pub fn write_cert(body: &CertBody, root: &str, signature: &[u8]) -> Result<String, LicenceError> {
    validate_cert(body)?;
    if signature.len() != 64 {
        return Err(LicenceError::Signature);
    }
    let envelope = CertEnvelope {
        format: 1,
        root: root.to_owned(),
        body: serde_json::to_value(body).map_err(|e| cert_error(&format!("{e}")))?,
        signature: to_hex(signature),
    };
    let mut text =
        serde_json::to_string_pretty(&envelope).map_err(|e| cert_error(&format!("{e}")))?;
    text.push('\n');
    Ok(text)
}

/// Reads a certificate (as JSON) and checks it with the roots in `keys`. A key in
/// [`REVOKED_KEYS`] is refused as withdrawn.
pub fn verify_cert(cert: &Value, keys: &[PublicKey]) -> Result<IssuingKey, LicenceError> {
    let envelope: CertEnvelope =
        serde_json::from_value(cert.clone()).map_err(|e| cert_error(&format!("{e}")))?;
    if envelope.format != 1 {
        return Err(cert_error("unknown format"));
    }
    let root = keys
        .iter()
        .find(|k| k.id == envelope.root)
        .ok_or_else(|| LicenceError::UnknownKey(envelope.root.clone()))?;
    check_signature(
        CERT_LABEL,
        &envelope.body,
        &envelope.signature,
        &root.ed25519,
    )
    .map_err(|_| cert_error("its signature doesn't match"))?;
    let body: CertBody =
        serde_json::from_value(envelope.body).map_err(|e| cert_error(&format!("{e}")))?;
    let ed25519 = validate_cert(&body)?;
    if REVOKED_KEYS.contains(&body.id.as_str()) {
        return Err(LicenceError::Withdrawn);
    }
    Ok(IssuingKey {
        root: envelope.root,
        id: body.id,
        ed25519,
        not_before: body.not_before,
        not_after: body.not_after,
        kinds: body.kinds,
        may_withdraw: body.may_withdraw,
    })
}

impl IssuingKey {
    /// Whether this key was allowed to sign a licence of `kind` made at `issued_at` that ends
    /// at `expires_at`.
    pub(crate) fn covers(
        &self,
        kind: Kind,
        issued_at: i64,
        expires_at: Option<i64>,
    ) -> Result<(), LicenceError> {
        let not_covered = |what: &str| LicenceError::NotCovered(what.to_owned());
        if issued_at < self.not_before || issued_at > self.not_after {
            return Err(not_covered("it was made outside the key's dates"));
        }
        let cap = self
            .kinds
            .get(&kind)
            .ok_or_else(|| not_covered("the key may not sign this kind"))?;
        let end = expires_at.ok_or_else(|| not_covered("a licence from it must end"))?;
        if end.saturating_sub(issued_at) > *cap {
            return Err(not_covered("it lasts longer than the key may sign"));
        }
        Ok(())
    }
}

/// A root's revocation of issuing keys, as it is signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationBody {
    pub revoked_keys: Vec<String>,
    pub issued_at: i64,
}

/// An issuing key's withdrawal of licences it signed, as it is signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WithdrawalBody {
    /// The issuing key that signed the licences, and signs this.
    pub key: String,
    /// Their issue ids.
    pub withdrawn: Vec<String>,
    pub issued_at: i64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RevocationWire {
    root: String,
    body: Value,
    signature: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct WithdrawalWire {
    cert: Value,
    body: Value,
    signature: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ListWire {
    format: u32,
    #[serde(default)]
    revocations: Vec<RevocationWire>,
    #[serde(default)]
    withdrawals: Vec<WithdrawalWire>,
}

/// Why a withdrawal list can't be used. A list is taken whole or not at all.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Almend's list of withdrawn licences isn't valid ({0})")]
pub struct ListError(pub String);

fn list_error(what: impl std::fmt::Display) -> ListError {
    ListError(what.to_string())
}

/// The bytes a root signs to revoke keys.
pub fn revocation_signing_bytes(body: &RevocationBody) -> Result<Vec<u8>, LicenceError> {
    signing_bytes_with(REVOKE_LABEL, body)
}

/// The bytes an issuing key signs to withdraw its licences.
pub fn withdrawal_signing_bytes(body: &WithdrawalBody) -> Result<Vec<u8>, LicenceError> {
    signing_bytes_with(WITHDRAW_LABEL, body)
}

fn signing_bytes_with(label: &[u8], body: &impl Serialize) -> Result<Vec<u8>, LicenceError> {
    let value = to_value(body)?;
    let mut out = label.to_vec();
    canonical(&value, &mut out)?;
    Ok(out)
}

/// Withdrawn licences and revoked issuing keys, every entry checked.
#[derive(Clone, Debug, PartialEq)]
pub struct Withdrawals {
    wire: ListWire,
    revoked: BTreeSet<String>,
    /// (issuing key id, issue id)
    withdrawn: BTreeSet<(String, String)>,
    /// Each withdrawal's certificate end, by its signature, for [`Withdrawals::merge`].
    ends: BTreeMap<String, i64>,
}

impl Default for Withdrawals {
    fn default() -> Self {
        Self::empty()
    }
}

impl Withdrawals {
    /// A list with nothing on it.
    pub fn empty() -> Self {
        Self {
            wire: ListWire {
                format: 1,
                ..ListWire::default()
            },
            revoked: BTreeSet::new(),
            withdrawn: BTreeSet::new(),
            ends: BTreeMap::new(),
        }
    }

    /// Reads a list and checks every entry with the roots in `keys`. One entry that doesn't
    /// check out refuses the whole list.
    pub fn read(bytes: &[u8], keys: &[PublicKey]) -> Result<Self, ListError> {
        if bytes.len() > MAX_LIST_BYTES {
            return Err(list_error("too large"));
        }
        let wire: ListWire = serde_json::from_slice(bytes).map_err(list_error)?;
        Self::from_wire(wire, keys)
    }

    fn from_wire(wire: ListWire, keys: &[PublicKey]) -> Result<Self, ListError> {
        if wire.format != 1 {
            return Err(list_error("unknown format"));
        }
        let mut revoked = BTreeSet::new();
        for r in &wire.revocations {
            let root = keys
                .iter()
                .find(|k| k.id == r.root)
                .ok_or_else(|| list_error(format!("an unknown root ({})", r.root)))?;
            check_signature(REVOKE_LABEL, &r.body, &r.signature, &root.ed25519)
                .map_err(|_| list_error("a revocation's signature doesn't match"))?;
            let body: RevocationBody =
                serde_json::from_value(r.body.clone()).map_err(list_error)?;
            if body.revoked_keys.is_empty() {
                return Err(list_error("a revocation that names no key"));
            }
            revoked.extend(body.revoked_keys);
        }
        let mut withdrawn = BTreeSet::new();
        let mut ends = BTreeMap::new();
        for w in &wire.withdrawals {
            // What a revoked key withdrew is ignored: it could name only its own licences, and
            // those are refused anyway. `merge` drops such entries.
            let issuer = match verify_cert(&w.cert, keys) {
                Ok(k) if revoked.contains(&k.id) => continue,
                Ok(k) => k,
                Err(LicenceError::Withdrawn) => continue,
                Err(e) => return Err(list_error(e)),
            };
            if !issuer.may_withdraw {
                return Err(list_error(
                    "a key that may not withdraw signed a withdrawal",
                ));
            }
            check_signature(WITHDRAW_LABEL, &w.body, &w.signature, &issuer.ed25519)
                .map_err(|_| list_error("a withdrawal's signature doesn't match"))?;
            let body: WithdrawalBody =
                serde_json::from_value(w.body.clone()).map_err(list_error)?;
            if body.key != issuer.id {
                return Err(list_error("a withdrawal names another key"));
            }
            if body.issued_at < issuer.not_before || body.issued_at > issuer.not_after {
                return Err(list_error("a withdrawal made outside its key's dates"));
            }
            ends.insert(w.signature.clone(), issuer.not_after);
            withdrawn.extend(body.withdrawn.into_iter().map(|id| (body.key.clone(), id)));
        }
        Ok(Self {
            wire,
            revoked,
            withdrawn,
            ends,
        })
    }

    /// This list with `newer`'s entries added, checked again with `keys`: revocations are never
    /// dropped, withdrawals are a union, and a withdrawal is dropped only once its key's
    /// certificate ended more than [`MAX_PRO_SECS`] before `now`, when every licence it could
    /// name has ended. So an older or partial list can't undo anything.
    pub fn merge(
        &self,
        newer: &Withdrawals,
        keys: &[PublicKey],
        now: i64,
    ) -> Result<Self, ListError> {
        let mut wire = self.wire.clone();
        for r in &newer.wire.revocations {
            if !wire.revocations.iter().any(|x| x.signature == r.signature) {
                wire.revocations.push(r.clone());
            }
        }
        for w in &newer.wire.withdrawals {
            if !wire.withdrawals.iter().any(|x| x.signature == w.signature) {
                wire.withdrawals.push(w.clone());
            }
        }
        // Only entries that were checked carry an end. What a revoked key withdrew has none
        // and is dropped, so a stolen key can't fill the list and block later revocations.
        wire.withdrawals.retain(|w| {
            self.ends
                .get(&w.signature)
                .or_else(|| newer.ends.get(&w.signature))
                .is_some_and(|end| end.saturating_add(MAX_PRO_SECS) >= now)
        });
        if serde_json::to_vec(&wire).map_err(list_error)?.len() > MAX_LIST_BYTES {
            return Err(list_error("too large"));
        }
        Self::from_wire(wire, keys)
    }

    /// The list as stored, to be read back with [`Withdrawals::read`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, ListError> {
        serde_json::to_vec(&self.wire).map_err(list_error)
    }

    /// Whether `licence` may still be used: not signed by a revoked issuing key, and not
    /// withdrawn by the key that signed it. A licence signed by a root can't be withdrawn here.
    pub fn check(&self, licence: &Licence) -> Result<(), LicenceError> {
        let Some(issuer) = licence.issuing_key.as_deref() else {
            return Ok(());
        };
        if self.revoked.contains(issuer) || REVOKED_KEYS.contains(&issuer) {
            return Err(LicenceError::Withdrawn);
        }
        if self
            .withdrawn
            .contains(&(issuer.to_owned(), licence.payload.issue_id.clone()))
        {
            return Err(LicenceError::Withdrawn);
        }
        Ok(())
    }

    /// The bytes for a list holding exactly these signed entries (for the service): each
    /// revocation as `(root id, body, signature)`, each withdrawal as
    /// `(certificate, body, signature)`.
    pub fn write(
        revocations: &[(String, RevocationBody, Vec<u8>)],
        withdrawals: &[(Value, WithdrawalBody, Vec<u8>)],
    ) -> Result<Vec<u8>, LicenceError> {
        let mut wire = ListWire {
            format: 1,
            ..ListWire::default()
        };
        for (root, body, sig) in revocations {
            wire.revocations.push(RevocationWire {
                root: root.clone(),
                body: to_value(body)?,
                signature: to_hex(sig),
            });
        }
        for (cert, body, sig) in withdrawals {
            wire.withdrawals.push(WithdrawalWire {
                cert: cert.clone(),
                body: to_value(body)?,
                signature: to_hex(sig),
            });
        }
        serde_json::to_vec(&wire).map_err(|e| crate::damaged(&format!("{e}")))
    }
}

fn to_value(body: &impl Serialize) -> Result<Value, LicenceError> {
    serde_json::to_value(body).map_err(|e| crate::damaged(&format!("{e}")))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
