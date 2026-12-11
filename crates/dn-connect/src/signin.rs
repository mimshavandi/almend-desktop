//! The Node's own sign-in, relayed through a paired desktop (design note, section 2): the
//! desktop starts it with `dn-connect-signin v1`, and later sends the browser's callback as
//! `dn-connect-callback v1`, sealed to the Node. Tokens and the PKCE verifier never leave the
//! Node; the desktop gets none.

use crate::{MAX_MESSAGE, Refusal, check_server_id, envelope, hex};
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, DeviceKeys, PublicIdentity};
use dn_sync::seal::{self, Sealed};
use dn_sync::signed::{self, Ctx, Envelope, Kind, lower_hex};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// The HPKE `info` of a sealed callback: a ciphertext made for another use can't be opened
/// as one.
pub const INFO: &[u8] = b"dn-connect-signin v1";

/// A callback address is at most this long (a code and a state are far less).
pub const MAX_CALLBACK: usize = 4096;

const MAX_REDIRECT: usize = 256;

/// `dn-connect-signin v1`, signed by a desktop.
pub struct ConnectSignin;

impl Kind for ConnectSignin {
    const LABEL: &'static str = "dn-connect-signin";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = SigninPayload;
    fn parse(fields: Value) -> Result<SigninPayload, String> {
        let p: SigninPayload = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        check_server_id(&p.server).map_err(|e| e.to_string())?;
        check_redirect(&p.redirect_uri)?;
        Ok(p)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigninPayload {
    pub server: String,
    /// Where the desktop's browser step lands: a loopback address (RFC 8252 section 7.3).
    pub redirect_uri: String,
}

/// A loopback redirect: `http://127.0.0.1:<port>/<path>` or `http://[::1]:<port>/<path>`,
/// with a port and a plain path, and no query, fragment or userinfo.
fn check_redirect(uri: &str) -> Result<(), String> {
    let bad = || {
        "redirect_uri isn't a loopback address (http://127.0.0.1:<port>/<path> or \
         http://[::1]:<port>/<path>)"
            .to_string()
    };
    if uri.len() > MAX_REDIRECT {
        return Err(bad());
    }
    let rest = uri
        .strip_prefix("http://127.0.0.1:")
        .or_else(|| uri.strip_prefix("http://[::1]:"))
        .ok_or_else(bad)?;
    let (port, path) = rest.split_once('/').ok_or_else(bad)?;
    let port_ok = !port.is_empty()
        && !port.starts_with('0')
        && port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u32>().is_ok_and(|p| (1..=65535).contains(&p));
    let path_ok = path
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'));
    (port_ok && path_ok).then_some(()).ok_or_else(bad)
}

/// The signed fields of a sign-in start, as a desktop writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigninBody {
    pub node: DeviceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    pub server: String,
    pub redirect_uri: String,
}

impl SigninBody {
    pub fn to_json(&self) -> Value {
        let mut m = envelope(self.node, self.signer, self.signed_at, self.nonce, None);
        m.insert("server".into(), self.server.clone().into());
        m.insert("redirect_uri".into(), self.redirect_uri.clone().into());
        Value::Object(m)
    }

    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        signed::sign::<ConnectSignin>(keys, &self.to_json())
    }
}

/// The envelope's checks, and that it starts a sign-in (`replaces` is null: it replaces no
/// config).
pub fn verify_signin(
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(Envelope, SigninPayload), Refusal> {
    let (envelope, p) = signed::verify::<ConnectSignin>(message, signature, ctx)?;
    if envelope.replaces.is_some() {
        return Err(Refusal::Invalid("a sign-in start replaces nothing".into()));
    }
    Ok((envelope, p))
}

/// `dn-connect-callback v1`, signed by a desktop: the callback for one sign-in the Node
/// started. The sealed callback travels beside the message, and the message binds it by its
/// hash, so another ciphertext can't be put under the signature.
pub struct ConnectCallback;

impl Kind for ConnectCallback {
    const LABEL: &'static str = "dn-connect-callback";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = CallbackPayload;
    fn parse(fields: Value) -> Result<CallbackPayload, String> {
        let p: CallbackPayload = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        check_server_id(&p.server).map_err(|e| e.to_string())?;
        lower_hex::<16>(&p.signin_id, "signin_id")?;
        lower_hex::<32>(&p.sealed_sha256, "sealed_sha256")?;
        Ok(p)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallbackPayload {
    pub server: String,
    /// The sign-in the Node started, 32 lowercase hex digits.
    pub signin_id: String,
    /// SHA-256 of the sealed callback (`enc` then ciphertext).
    pub sealed_sha256: String,
}

/// A sealed callback is the X25519 key it was made with and a ciphertext no longer than the
/// longest callback and its 16-byte tag; anything else is refused before it is hashed or
/// opened.
fn check_sealed(sealed: &Sealed) -> Result<(), Refusal> {
    (sealed.enc.len() == 32 && sealed.ciphertext.len() <= MAX_CALLBACK + 16)
        .then_some(())
        .ok_or(Refusal::SealedMismatch)
}

/// SHA-256 of a sealed callback: its encapsulated key, then its ciphertext.
pub fn sealed_sha256(sealed: &Sealed) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(&sealed.enc);
    h.update(&sealed.ciphertext);
    h.finalize().into()
}

/// Seals the browser's callback address to the Node for one sign-in. `aad` is the sign-in
/// id, so it opens only for that sign-in.
pub fn seal_callback(
    node: &PublicIdentity,
    signin_id: &[u8; 16],
    callback: &str,
) -> Result<Sealed, String> {
    if callback.is_empty() || callback.len() > MAX_CALLBACK {
        return Err(format!("a callback is 1 to {MAX_CALLBACK} bytes"));
    }
    seal::seal_to_device(node, INFO, signin_id, callback.as_bytes()).map_err(|e| e.to_string())
}

/// Opens a sealed callback, for the sign-in `signin_id` only.
pub fn open_callback(
    node: &DeviceKeys,
    signin_id: &[u8; 16],
    sealed: &Sealed,
) -> Result<String, Refusal> {
    check_sealed(sealed)?;
    let plain =
        seal::open_from(node, INFO, signin_id, sealed).map_err(|_| Refusal::SealedMismatch)?;
    String::from_utf8(plain.to_vec()).map_err(|_| Refusal::SealedMismatch)
}

/// The signed fields of a callback message, as a desktop writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallbackBody {
    pub node: DeviceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    pub server: String,
    pub signin_id: [u8; 16],
    pub sealed_sha256: [u8; 32],
}

impl CallbackBody {
    pub fn to_json(&self) -> Value {
        let mut m = envelope(self.node, self.signer, self.signed_at, self.nonce, None);
        for (k, v) in [
            ("server", json!(self.server)),
            ("signin_id", json!(hex(&self.signin_id))),
            ("sealed_sha256", json!(hex(&self.sealed_sha256))),
        ] {
            m.insert(k.into(), v);
        }
        Value::Object(m)
    }

    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        signed::sign::<ConnectCallback>(keys, &self.to_json())
    }
}

/// A callback message that passed the envelope's checks and names this sealed callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedCallback {
    pub envelope: Envelope,
    pub server: String,
    pub signin_id: [u8; 16],
}

/// The envelope's checks, and that `sealed` is the callback the message was signed for. That
/// the Node started this sign-in, and the callback's `state`, are the Node's to check when
/// it opens the callback ([`open_callback`]).
pub fn verify_callback(
    message: &[u8],
    signature: &[u8],
    sealed: &Sealed,
    ctx: &Ctx<'_>,
) -> Result<VerifiedCallback, Refusal> {
    check_sealed(sealed)?;
    let (envelope, p) = signed::verify::<ConnectCallback>(message, signature, ctx)?;
    if envelope.replaces.is_some() {
        return Err(Refusal::Invalid("a callback replaces nothing".into()));
    }
    let want = lower_hex::<32>(&p.sealed_sha256, "sealed_sha256").map_err(Refusal::Invalid)?;
    if want != sealed_sha256(sealed) {
        return Err(Refusal::SealedMismatch);
    }
    let signin_id = lower_hex::<16>(&p.signin_id, "signin_id").map_err(Refusal::Invalid)?;
    Ok(VerifiedCallback {
        envelope,
        server: p.server,
        signin_id,
    })
}

/// A sign-in the Node started and is waiting on: what it checks a callback against. It lives
/// in the Node's memory for at most ten minutes (design note, section 2); the verifier never
/// leaves it.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingSignin {
    /// The sign-in id the Node made (16 random bytes).
    pub id: [u8; 16],
    pub server: String,
    /// The desktop that started it: the only one whose callback counts.
    pub signer: DeviceId,
    /// The redirect address the desktop gave, which the callback must come back to.
    pub redirect_uri: String,
    /// The `state` the Node put in the authorization address.
    pub state: String,
    /// The PKCE verifier. Never printed.
    pub verifier: String,
    /// Unix milliseconds on the Node's clock.
    pub expires_at: i64,
}

impl std::fmt::Debug for PendingSignin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingSignin")
            .field("id", &hex(&self.id))
            .field("server", &self.server)
            .field("signer", &self.signer.to_hex())
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// Whether a callback (opened by [`open_callback`] from a message [`verify_callback`] passed)
/// is the answer to `pending`: the same sign-in, server and desktop, not expired, at the
/// redirect address the sign-in started with, and carrying its `state`.
///
/// **The Node calls it inside the transaction that deletes the pending sign-in**, so a
/// callback is used once: a replay finds no row. A refused callback deletes the row too.
pub fn check_callback(
    pending: &PendingSignin,
    verified: &VerifiedCallback,
    callback: &str,
    now_ms: i64,
) -> Result<(), Refusal> {
    if verified.signin_id != pending.id
        || verified.server != pending.server
        || verified.envelope.signer != pending.signer
    {
        return Err(Refusal::WrongSignin);
    }
    if now_ms > pending.expires_at {
        return Err(Refusal::SigninExpired);
    }
    // An exact prefix: the redirect address, then the query (or nothing).
    let query = callback
        .strip_prefix(pending.redirect_uri.as_str())
        .and_then(|rest| rest.strip_prefix('?'))
        .ok_or(Refusal::WrongSignin)?;
    let mut states = query.split('&').filter_map(|kv| kv.strip_prefix("state="));
    let (Some(state), None) = (states.next(), states.next()) else {
        return Err(Refusal::BadState);
    };
    if !constant_time_eq(state.as_bytes(), pending.state.as_bytes()) {
        return Err(Refusal::BadState);
    }
    Ok(())
}

/// Equal bytes, taking the same time whatever the first difference.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |d, (x, y)| d | (x ^ y)) == 0
}
