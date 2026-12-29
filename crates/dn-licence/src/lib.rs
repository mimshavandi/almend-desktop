//! The signed, offline licence file (ADR-0013 §6, ADR-0014 §9a).
//!
//! A licence is a small JSON file: who it's for, what it includes, what kind it is and when
//! it ends, signed with Ed25519 by Almend. This crate reads and checks it on the device.
//! There is no network code here: nothing is sent anywhere, at any time.
//!
//! # The file (format 1)
//!
//! ```json
//! {
//!   "format": 1,
//!   "key": "2026-1",
//!   "payload": {
//!     "entitlements": ["node"],
//!     "expires_at": 1798761600,
//!     "issue_id": "L-0001",
//!     "issued_at": 1795000000,
//!     "kind": "alpha",
//!     "licensee": "Jo Rivera"
//!   },
//!   "signature": "<128 hex digits>"
//! }
//! ```
//!
//! - `key` names the public key that signed it, so a key can be replaced without breaking
//!   older files.
//! - The signature is detached: it covers [`SIGNING_LABEL`] followed by the payload in
//!   canonical JSON (object keys sorted by their UTF-8 bytes, no spaces, integers only).
//!   The payload is checked in the form it was read, so how the file is laid out doesn't
//!   matter, and what is checked is exactly what is used.
//! - Unknown fields are refused, in the envelope and in the payload. A newer format is
//!   refused with a message, never half-read.
//!
//! # Format 2 (ADR-0041)
//!
//! A licence from the licence service is signed by a short-lived issuing key, and carries that
//! key's certificate in `cert`, signed by a root key in [`TRUSTED`]. [`verify`] checks the
//! chain, the certificate's dates and caps, and [`REVOKED_KEYS`]; withdrawals a device has
//! learned are checked with [`Withdrawals::check`]. See [`chain`].
//!
//! # Format 3: bound to a Node
//!
//! A format 3 licence is a format 2 licence with a signed `binding`: the public key of the Node
//! it belongs to, and how many computers and phones may be paired with that Node. The signature
//! covers [`BOUND_SIGNING_LABEL`] followed by the canonical object `{"binding": …, "payload": …}`.
//! A bound licence always ends: the Node renews it. [`Licence::check_node`] tells a Node whether
//! the licence is its own. A version of Almend that knows only formats 1 and 2 refuses a format 3
//! file with "Update Almend".
//!
//! # Time
//!
//! The caller passes the time, and keeps the latest time it has seen. A clock that went back
//! by more than [`CLOCK_SLACK`] is refused with "check your computer's clock" instead of being
//! trusted ([`checked_now`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod chain;

pub use chain::{
    CertBody, IssuingKey, ListError, REVOKED_KEYS, RevocationBody, WithdrawalBody, Withdrawals,
};

/// The format of a licence signed by a root key.
pub const FORMAT: u32 = 1;

/// The format of a licence signed by an issuing key, with its certificate (ADR-0041 §3).
pub const FORMAT_CERTIFIED: u32 = 2;

/// The format of a licence signed by an issuing key and bound to one Node, with the plan's
/// device limits.
pub const FORMAT_BOUND: u32 = 3;

/// Signed in front of the canonical payload, so a licence signature is never valid for
/// anything else the same key might sign.
pub const SIGNING_LABEL: &[u8] = b"almend-licence/1\n";

/// Signed in front of a format 3 licence's canonical `{"binding", "payload"}` object.
pub const BOUND_SIGNING_LABEL: &[u8] = b"almend-licence/3\n";

/// The most computers or phones a binding may allow; more is refused as a damaged file.
pub const MAX_DEVICES: u32 = 1000;

/// The entitlement for the Almend Node (`dn node run`, `dn node pair`).
pub const NODE: &str = "node";

/// How far back the clock may move before a licence check refuses to trust it: one day.
pub const CLOCK_SLACK: i64 = 86_400;

/// A licence file is small; anything larger is refused before it is parsed.
pub const MAX_FILE_BYTES: usize = 64 * 1024;

/// A public key this build trusts for licences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PublicKey {
    /// The name a licence file gives in `key`.
    pub id: &'static str,
    /// The Ed25519 public key.
    pub ed25519: [u8; 32],
}

/// The root keys this build trusts. Only the public halves: the signing keys stay with the
/// owner, offline, outside every repository (#377). A root signs licences itself (format 1)
/// or certifies issuing keys (format 2, ADR-0041).
pub const TRUSTED: &[PublicKey] = &[PublicKey {
    id: "2026-1",
    ed25519: [
        0xeb, 0x43, 0xe8, 0x7b, 0x34, 0x63, 0x7b, 0xe7, 0x78, 0xa0, 0xfa, 0x77, 0xa7, 0x16, 0x55,
        0xe2, 0x7e, 0x34, 0x7e, 0x42, 0x9a, 0x6f, 0x1b, 0xc1, 0x0b, 0x8f, 0xfb, 0x5f, 0x56, 0xa6,
        0x69, 0x82,
    ],
}];

/// What a licence is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// A time-limited trial.
    Trial,
    /// A founding-member licence.
    Founding,
    /// An Almend Pro licence. The name `pro` stays in signed licence files, so they still read.
    Pro,
    /// A hand-signed licence for the alpha.
    Alpha,
}

impl Kind {
    /// Kinds that must say when they end.
    fn must_end(self) -> bool {
        matches!(self, Self::Trial | Self::Alpha)
    }
}

/// What a licence says, as it is signed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    /// Almend's id for this licence, for a refresh the person asks for.
    pub issue_id: String,
    /// Who it is for, shown as plain text.
    pub licensee: String,
    pub kind: Kind,
    /// What it includes: [`NODE`] and add-on ids.
    pub entitlements: Vec<String>,
    /// When it was made, Unix seconds.
    pub issued_at: i64,
    /// When it ends, Unix seconds; `None` for a licence that doesn't end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
}

/// Which Node a format 3 licence belongs to, and how many devices may be paired with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    /// The Node's Ed25519 public key: 64 lowercase hex digits.
    pub node: String,
    /// Computers that may be paired, the Node included (at least 1).
    pub max_computers: u32,
    /// Phones that may be paired.
    pub max_phones: u32,
}

/// A licence whose signature checked out with a trusted key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Licence {
    /// The id of the key that signed it.
    pub key: String,
    /// The issuing key's id for a format 2 or 3 licence; `None` when a root signed it.
    pub issuing_key: Option<String>,
    pub payload: Payload,
    /// The Node it belongs to, for a format 3 licence; `None` for formats 1 and 2.
    pub binding: Option<Binding>,
}

/// The file as stored.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    format: u32,
    key: String,
    /// The issuing key's certificate, in formats 2 and 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cert: Option<Value>,
    payload: Value,
    /// The Node binding, in format 3 only. An explicit `null` is refused, not read as absent.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    binding: Option<Value>,
    signature: String,
}

/// Why a licence file can't be used. Each message completes "The licence can't be used: …".
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LicenceError {
    #[error("it isn't a valid Almend licence file ({0})")]
    Damaged(String),
    #[error("it's in a newer format ({0}). Update Almend to use it")]
    NewerFormat(u32),
    #[error("it was signed with a key this version of Almend doesn't know ({0})")]
    UnknownKey(String),
    #[error("its signature doesn't match")]
    Signature,
    /// The clock is more than [`CLOCK_SLACK`] behind the latest time seen, or before the
    /// licence was made.
    #[error("this computer's clock is behind. Check your computer's date and time")]
    ClockBehind,
    /// The issuing key's certificate in a format 2 file doesn't check out.
    #[error("the certificate of the key that signed it isn't valid ({0})")]
    Certificate(String),
    /// The issuing key wasn't allowed to sign this licence.
    #[error("the key that signed it wasn't allowed to ({0})")]
    NotCovered(String),
    /// Withdrawn (a refund, a replacement) or signed by a revoked issuing key.
    #[error(
        "it was withdrawn, for example after a refund or a replacement. Restore your purchase to get your current licence"
    )]
    Withdrawn,
    /// A format 3 licence bound to another Node.
    #[error(
        "it belongs to another Node. Restore your purchase on this computer, or make it your Node"
    )]
    OtherNode,
}

/// [`verify`], then [`Withdrawals::check`]: the whole check of ADR-0041 §3, for every caller
/// that holds a withdrawal list (the Node does).
pub fn verify_with(
    file: &[u8],
    keys: &[PublicKey],
    withdrawals: &Withdrawals,
) -> Result<Licence, LicenceError> {
    let licence = verify(file, keys)?;
    withdrawals.check(&licence)?;
    Ok(licence)
}

/// Reads `file` and checks its signature with `keys` (normally [`TRUSTED`]), and for format 2
/// the certificate, its caps and [`REVOKED_KEYS`]. It doesn't know withdrawals a device has
/// learned: use [`verify_with`] where a list is kept. The dates are checked separately, by
/// [`Licence::status`].
pub fn verify(file: &[u8], keys: &[PublicKey]) -> Result<Licence, LicenceError> {
    if file.len() > MAX_FILE_BYTES {
        return Err(damaged("too large"));
    }
    let envelope: Envelope = serde_json::from_slice(file).map_err(|e| damaged(&format!("{e}")))?;
    let issuer = match (envelope.format, &envelope.cert) {
        (FORMAT, None) => None,
        (FORMAT_CERTIFIED | FORMAT_BOUND, Some(cert)) => {
            let issuer = chain::verify_cert(cert, keys)?;
            if issuer.id != envelope.key {
                return Err(LicenceError::Certificate(
                    "it belongs to another key".to_owned(),
                ));
            }
            Some(issuer)
        }
        (FORMAT, Some(_)) => return Err(damaged("a certificate in a format 1 file")),
        (FORMAT_CERTIFIED | FORMAT_BOUND, None) => return Err(damaged("no certificate")),
        (f, _) if f > FORMAT_BOUND => return Err(LicenceError::NewerFormat(f)),
        _ => return Err(damaged("unknown format")),
    };
    let public = match &issuer {
        Some(i) => i.ed25519,
        None => {
            keys.iter()
                .find(|k| k.id == envelope.key)
                .ok_or_else(|| LicenceError::UnknownKey(envelope.key.clone()))?
                .ed25519
        }
    };
    let binding = match (envelope.format, envelope.binding) {
        (FORMAT_BOUND, Some(binding)) => {
            chain::check_signature(
                BOUND_SIGNING_LABEL,
                &bound_value(&envelope.payload, &binding),
                &envelope.signature,
                &public,
            )?;
            Some(serde_json::from_value::<Binding>(binding).map_err(|e| damaged(&format!("{e}")))?)
        }
        (FORMAT_BOUND, None) => return Err(damaged("no binding in a format 3 file")),
        (_, Some(_)) => return Err(damaged("a binding in a format 1 or 2 file")),
        (_, None) => {
            chain::check_signature(
                SIGNING_LABEL,
                &envelope.payload,
                &envelope.signature,
                &public,
            )?;
            None
        }
    };
    let payload: Payload =
        serde_json::from_value(envelope.payload).map_err(|e| damaged(&format!("{e}")))?;
    if let Some(i) = &issuer {
        i.covers(payload.kind, payload.issued_at, payload.expires_at)?;
    }
    validate(&payload)?;
    if let Some(b) = &binding {
        validate_binding(&payload, b)?;
    }
    Ok(Licence {
        key: envelope.key,
        issuing_key: issuer.map(|i| i.id),
        payload,
        binding,
    })
}

/// A field that, when present, must not be `null`.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Err(serde::de::Error::custom("a null binding")),
        v => Ok(Some(v)),
    }
}

/// The object a format 3 signature covers.
fn bound_value(payload: &Value, binding: &Value) -> Value {
    serde_json::json!({ "binding": binding, "payload": payload })
}

/// The bytes the licence service signs for a format 3 licence: [`BOUND_SIGNING_LABEL`] and the
/// canonical `{"binding", "payload"}` object.
pub fn bound_signing_bytes(payload: &Payload, binding: &Binding) -> Result<Vec<u8>, LicenceError> {
    validate(payload)?;
    validate_binding(payload, binding)?;
    let value = bound_value(
        &serde_json::to_value(payload).map_err(|e| damaged(&format!("{e}")))?,
        &serde_json::to_value(binding).map_err(|e| damaged(&format!("{e}")))?,
    );
    let mut out = BOUND_SIGNING_LABEL.to_vec();
    canonical(&value, &mut out)?;
    Ok(out)
}

/// The format 3 licence file for `payload` bound by `binding`, signed by the issuing key that
/// `cert` certifies, with the 64-byte `signature` over [`bound_signing_bytes`]. For the licence
/// service; the app never signs.
pub fn write_bound_file(
    payload: &Payload,
    binding: &Binding,
    cert: &str,
    signature: &[u8],
) -> Result<String, LicenceError> {
    validate_binding(payload, binding)?;
    let mut envelope = certified_envelope(payload, cert, signature)?;
    envelope.format = FORMAT_BOUND;
    envelope.binding = Some(serde_json::to_value(binding).map_err(|e| damaged(&format!("{e}")))?);
    envelope_text(envelope)
}

/// The bytes a signer signs for `payload`: [`SIGNING_LABEL`] and the canonical payload.
pub fn signing_bytes(payload: &Payload) -> Result<Vec<u8>, LicenceError> {
    validate(payload)?;
    let value = serde_json::to_value(payload).map_err(|e| damaged(&format!("{e}")))?;
    let mut out = SIGNING_LABEL.to_vec();
    canonical(&value, &mut out)?;
    Ok(out)
}

/// The licence file for `payload`, signed by key `key` with the 64-byte Ed25519
/// `signature` over [`signing_bytes`]. For the signing tool; the app never signs.
pub fn write_file(payload: &Payload, key: &str, signature: &[u8]) -> Result<String, LicenceError> {
    validate(payload)?;
    if signature.len() != 64 {
        return Err(LicenceError::Signature);
    }
    envelope_text(Envelope {
        format: FORMAT,
        key: key.to_owned(),
        cert: None,
        payload: serde_json::to_value(payload).map_err(|e| damaged(&format!("{e}")))?,
        binding: None,
        signature: chain::to_hex(signature),
    })
}

/// The format 2 licence file for `payload`, signed by the issuing key that `cert` (its
/// certificate's text) certifies, with the 64-byte `signature` over [`signing_bytes`]. For the
/// licence service; the app never signs. The certificate is not checked here: [`verify`] does
/// that, and the service checks its own file before it hands it out.
pub fn write_certified_file(
    payload: &Payload,
    cert: &str,
    signature: &[u8],
) -> Result<String, LicenceError> {
    envelope_text(certified_envelope(payload, cert, signature)?)
}

fn certified_envelope(
    payload: &Payload,
    cert: &str,
    signature: &[u8],
) -> Result<Envelope, LicenceError> {
    validate(payload)?;
    if signature.len() != 64 {
        return Err(LicenceError::Signature);
    }
    let cert: Value =
        serde_json::from_str(cert).map_err(|e| LicenceError::Certificate(format!("{e}")))?;
    let key = cert
        .get("body")
        .and_then(|b| b.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| LicenceError::Certificate("no key id".to_owned()))?
        .to_owned();
    Ok(Envelope {
        format: FORMAT_CERTIFIED,
        key,
        cert: Some(cert),
        payload: serde_json::to_value(payload).map_err(|e| damaged(&format!("{e}")))?,
        binding: None,
        signature: chain::to_hex(signature),
    })
}

fn envelope_text(envelope: Envelope) -> Result<String, LicenceError> {
    let mut text = serde_json::to_string_pretty(&envelope).map_err(|e| damaged(&format!("{e}")))?;
    text.push('\n');
    Ok(text)
}

/// The time to check a licence against, given the clock `now` and the latest time this
/// device has seen. Moving the clock back a little uses the latest time seen, so it never
/// buys time; more than [`CLOCK_SLACK`] back is refused.
pub fn checked_now(now: i64, latest_seen: Option<i64>) -> Result<i64, LicenceError> {
    match latest_seen {
        Some(seen) if now.saturating_add(CLOCK_SLACK) < seen => Err(LicenceError::ClockBehind),
        Some(seen) => Ok(now.max(seen)),
        None => Ok(now),
    }
}

/// A licence's state for one entitlement, as the Node reports it and the app shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// The licence covers it now.
    Valid {
        kind: Kind,
        licensee: String,
        /// Unix seconds; `None` when it doesn't end.
        expires_at: Option<i64>,
    },
    /// The licence ended.
    Ended {
        kind: Kind,
        licensee: String,
        /// Unix seconds.
        ended_at: i64,
    },
    /// No licence file.
    Missing,
    /// A file that can't be used, with the reason in words.
    Unusable { reason: String },
}

impl Status {
    /// The state for a file that couldn't be read or checked.
    pub fn unusable(error: &LicenceError) -> Self {
        Self::Unusable {
            reason: error.to_string(),
        }
    }

    /// True when the licensed feature may run.
    pub fn allows_use(&self) -> bool {
        matches!(self, Self::Valid { .. })
    }
}

impl Licence {
    /// Whether this licence may be used on the Node whose Ed25519 public key is `node`
    /// (64 hex digits). A format 3 licence works only on its own Node; formats 1 and 2 name no
    /// Node, and the caller decides whether it still accepts them.
    pub fn check_node(&self, node: &str) -> Result<(), LicenceError> {
        match &self.binding {
            Some(b) if !b.node.eq_ignore_ascii_case(node.trim()) => Err(LicenceError::OtherNode),
            _ => Ok(()),
        }
    }

    /// Whether this licence covers `entitlement` at `now` (from [`checked_now`]).
    pub fn status(&self, entitlement: &str, now: i64) -> Status {
        let p = &self.payload;
        if now.saturating_add(CLOCK_SLACK) < p.issued_at {
            return Status::unusable(&LicenceError::ClockBehind);
        }
        if !p.entitlements.iter().any(|e| e == entitlement) {
            let what = if entitlement == NODE {
                "the Node"
            } else {
                "this add-on"
            };
            return Status::Unusable {
                reason: format!("it doesn't include {what}"),
            };
        }
        match p.expires_at {
            Some(end) if now >= end => Status::Ended {
                kind: p.kind,
                licensee: p.licensee.clone(),
                ended_at: end,
            },
            expires_at => Status::Valid {
                kind: p.kind,
                licensee: p.licensee.clone(),
                expires_at,
            },
        }
    }
}

fn damaged(what: &str) -> LicenceError {
    LicenceError::Damaged(what.to_owned())
}

/// What every licence must hold, whoever made it.
fn validate(p: &Payload) -> Result<(), LicenceError> {
    if p.issue_id.trim().is_empty() {
        return Err(damaged("no issue id"));
    }
    if p.licensee.trim().is_empty() {
        return Err(damaged("no licensee"));
    }
    if p.entitlements.is_empty() || p.entitlements.iter().any(|e| e.trim().is_empty()) {
        return Err(damaged("no entitlements"));
    }
    match p.expires_at {
        None if p.kind.must_end() => Err(damaged("a trial or alpha licence must end")),
        Some(end) if end <= p.issued_at => Err(damaged("it ends before it starts")),
        _ => Ok(()),
    }
}

/// What a binding must hold. A bound licence always ends, because the Node renews it.
fn validate_binding(p: &Payload, b: &Binding) -> Result<(), LicenceError> {
    let lower_hex = |c: u8| c.is_ascii_digit() || (b'a'..=b'f').contains(&c);
    if b.node.len() != 64 || !b.node.bytes().all(lower_hex) {
        return Err(damaged("the Node's key isn't 64 lowercase hex digits"));
    }
    if b.max_computers == 0 || b.max_computers > MAX_DEVICES || b.max_phones > MAX_DEVICES {
        return Err(damaged("the device limits are out of range"));
    }
    if p.expires_at.is_none() {
        return Err(damaged("a licence bound to a Node must end"));
    }
    Ok(())
}

/// Canonical JSON: object keys sorted by their UTF-8 bytes, no spaces, integers only.
fn canonical(value: &Value, out: &mut Vec<u8>) -> Result<(), LicenceError> {
    match value {
        Value::Null => out.extend_from_slice(b"null"),
        Value::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Value::Number(n) => {
            if !(n.is_i64() || n.is_u64()) {
                return Err(damaged("a number that isn't a whole number"));
            }
            out.extend_from_slice(n.to_string().as_bytes());
        }
        Value::String(s) => string(s, out)?,
        Value::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                canonical(item, out)?;
            }
            out.push(b']');
        }
        Value::Object(map) => {
            // Sorted here, whatever order the map keeps (serde_json's `preserve_order`).
            let sorted: BTreeMap<&str, &Value> = map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            out.push(b'{');
            for (i, (k, v)) in sorted.into_iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                string(k, out)?;
                out.push(b':');
                canonical(v, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

fn string(s: &str, out: &mut Vec<u8>) -> Result<(), LicenceError> {
    let text = serde_json::to_string(s).map_err(|e| damaged(&format!("{e}")))?;
    out.extend_from_slice(text.as_bytes());
    Ok(())
}

fn hex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    // Digits only: `from_str_radix` alone would also take a sign.
    if !s.len().is_multiple_of(2) || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod chain_tests;
#[cfg(test)]
mod tests;
