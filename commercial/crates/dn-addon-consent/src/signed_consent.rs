// SPDX-License-Identifier: Elastic-2.0
//! An add-on's consent signed on a paired desktop (ADR-0014 §6a), one code for both ends:
//! the desktop builds its body ([`ConsentBody`]) and signs it ([`sign_consent`]); the Node
//! checks a received one ([`verify_consent`], steps 1 to 6 of "What the Node checks", each
//! with its refusal code) and a stored one again at every load ([`verify_stored`]). Steps 7
//! and 8 are [`crate::consent::apply_consent`]'s.
//!
//! The consent is a kind of signed message on the envelope in [`dn_sync_engine::signed`]: steps 1
//! to 4 are the envelope's, and this module adds its own fields and steps 5 and 6.

use crate::consent::{SignedConsent, StoredConsent};
use crate::load::{SignedGrants, SignedOrigin, SignedPermission, SignedScope};
use crate::load::{declares, parse_scope_for};
use dn_core::origin::OriginId;
use dn_plugin_api::{
    Permission, PermissionRequest, PluginId, PluginManifest, manifest_sha256,
    permission_request_sha256,
};
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync_engine::signed::{self, lower_hex};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::json;

#[cfg(test)]
mod kinds;
#[cfg(test)]
mod tests;

/// The add-on consent as a kind of signed message: `dn-addon-consent v1`, signed by a
/// desktop.
pub struct AddonConsent;

impl signed::Kind for AddonConsent {
    const LABEL: &'static str = "dn-addon-consent";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = Payload;
    fn parse(fields: serde_json::Value) -> Result<Payload, String> {
        parse_payload(fields)
    }
}

/// The most a consent message may be: 16 KiB, the most an inner call over the Relay may be
/// (ADR-0016), so a consent is accepted or refused the same on the direct route and the
/// Relay. A real one is a few KiB (a handful of requests); the cap also keeps a member who
/// has no valid signature from making the Node parse more.
pub const MAX_MESSAGE: usize = 16 * 1024;

/// A consent as a desktop sends it in `AddonConsent`: the label and `body` (the signed
/// fields, ADR-0014 §6a "What's signed") in canonical JSON, and its Ed25519 signature by
/// `keys`. Fails if `body` has no canonical form (a fraction, an integer beyond 2^53 − 1).
/// The desktop's half: a Node's terminal can't grant, so the Node only verifies.
pub fn sign_consent(
    keys: &DeviceKeys,
    body: &serde_json::Value,
) -> Result<(Vec<u8>, [u8; 64]), String> {
    signed::sign::<AddonConsent>(keys, body)
}

/// The signed fields of one consent, as the desktop decides them: [`ConsentBody::new`] for
/// the running manifest, then [`ConsentBody::decide`] once for each of its requests and
/// [`ConsentBody::allow_origin`] for each service whose content it may read, and
/// [`ConsentBody::sign`]. The Node refuses a decision for a request the manifest doesn't
/// make, a request decided twice, an origin twice, and an origin its request doesn't declare.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConsentBody {
    /// The Node the consent is for.
    pub node: DeviceId,
    /// This desktop.
    pub signer: DeviceId,
    pub addon: PluginId,
    pub version: String,
    pub manifest_sha256: [u8; 32],
    /// `false` turns the add-on off: it is allowed nothing.
    pub enabled: bool,
    pub permissions: Vec<(Permission, SignedPermission)>,
    pub origins: Vec<SignedOrigin>,
    /// Unix milliseconds, this desktop's clock; within ten minutes of the Node's.
    pub signed_at: i64,
    /// Fresh random bytes for each consent.
    pub nonce: [u8; 16],
    /// The add-on's last applied nonce the Node showed (`last_nonce` in its list), `None`
    /// when it showed none.
    pub replaces: Option<[u8; 16]>,
}

impl ConsentBody {
    /// A consent for `manifest` as it runs on the Node, turned on, with nothing decided yet.
    pub fn new(
        node: DeviceId,
        signer: DeviceId,
        manifest: &PluginManifest,
        signed_at: i64,
        nonce: [u8; 16],
        replaces: Option<[u8; 16]>,
    ) -> Self {
        Self {
            node,
            signer,
            addon: manifest.id.clone(),
            version: manifest.version.clone(),
            manifest_sha256: manifest_sha256(manifest),
            enabled: true,
            permissions: Vec::new(),
            origins: Vec::new(),
            signed_at,
            nonce,
            replaces,
        }
    }

    /// Decides `request` of `manifest`: allowed or not, with `scope` in its permission's
    /// form (see [`SignedScope`]).
    pub fn decide(
        &mut self,
        manifest: &PluginManifest,
        request: &PermissionRequest,
        allowed: bool,
        scope: SignedScope,
    ) {
        self.permissions.push((
            request.permission(),
            SignedPermission {
                request_sha256: permission_request_sha256(manifest.api_major, request),
                allowed,
                scope,
            },
        ));
    }

    /// Lets the add-on read `origin`'s content, declared by `request` of `manifest` (a
    /// `tools_call` naming that service's tools), and says whether that content may go to a
    /// cloud model (ADR-0022 Amendment A).
    pub fn allow_origin(
        &mut self,
        manifest: &PluginManifest,
        request: &PermissionRequest,
        origin: OriginId,
        cloud: bool,
    ) {
        self.origins.push(SignedOrigin {
            origin,
            request_sha256: permission_request_sha256(manifest.api_major, request),
            cloud,
        });
    }

    /// The fields as they're signed. Fails for a scope that has no signed form.
    pub fn to_json(&self) -> Result<serde_json::Value, String> {
        let permissions = self
            .permissions
            .iter()
            .map(|(permission, p)| {
                Ok(json!({
                    "permission": permission,
                    "request_sha256": hex(&p.request_sha256),
                    "allowed": p.allowed,
                    "scope": serde_json::to_value(&p.scope).map_err(|e| e.to_string())?,
                }))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let origins: Vec<_> = self
            .origins
            .iter()
            .map(|o| {
                json!({
                    "origin": o.origin,
                    "request_sha256": hex(&o.request_sha256),
                    "cloud": o.cloud,
                })
            })
            .collect();
        Ok(json!({
            "node": self.node.to_hex(),
            "signer": self.signer.to_hex(),
            "addon": self.addon,
            "version": self.version,
            "manifest_sha256": hex(&self.manifest_sha256),
            "enabled": self.enabled,
            "permissions": permissions,
            "origins": origins,
            "signed_at": self.signed_at,
            "nonce": hex(&self.nonce),
            "replaces": self.replaces.map(|r| hex(&r)),
        }))
    }

    /// The message and its signature by `keys`, as [`sign_consent`] makes them: what the
    /// desktop sends in `AddonConsent` (each base64url).
    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        sign_consent(keys, &self.to_json()?)
    }
}

/// What a check needs from the Node.
#[derive(Clone, Copy)]
pub struct VerifyCtx<'a> {
    /// This Node's device id.
    pub node: DeviceId,
    /// The Node's database, for the signer in dn-sync's device list.
    pub devices: &'a Connection,
    /// The Node's clock, Unix milliseconds.
    pub now_ms: i64,
    /// The manifests of the add-ons in the Node's build.
    pub addons: &'a [PluginManifest],
}

/// A consent that passed steps 1 to 6: what `apply_consent` stores, and what it grants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub consent: SignedConsent,
    pub grants: SignedGrants,
}

/// Why a consent was refused, with its code on the paired channel. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Step 1: not the one canonical form of the signed fields; says what's wrong.
    Malformed(String),
    /// Step 2: it names another Node.
    WrongNode,
    /// Step 3: the signer isn't in the device list, or was removed.
    NotAMember,
    /// Step 3: the signer is a member, but not a desktop.
    NotADesktop,
    /// Step 3: the signature doesn't check under strict Ed25519.
    BadSignature,
    /// Step 3: signed before the signer joined the group.
    BeforePairing { signed_at: i64, added_at: i64 },
    /// Step 4: more than ten minutes from the Node's clock.
    Clock { signed_at: i64, now_ms: i64 },
    /// Step 5: no add-on with this id in the Node's build.
    UnknownAddon(String),
    /// Step 5: the add-on runs another version or manifest than the one consented to.
    ManifestChanged { signed: String, running: String },
    /// Step 6: a permission or origin the running manifest doesn't ask for; says which.
    NotAsked(String),
    /// The device list couldn't be read: `unavailable` on the wire, with no detail (the
    /// cause goes to the Node's log only). Retryable.
    Unavailable(String),
}

impl Refusal {
    /// The refusal code on the paired channel.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Malformed(_) => "malformed",
            Self::WrongNode => "wrong_node",
            Self::NotAMember => "not_a_member",
            Self::NotADesktop => "not_a_desktop",
            Self::BadSignature => "bad_signature",
            Self::BeforePairing { .. } => "before_pairing",
            Self::Clock { .. } => "clock",
            Self::UnknownAddon(_) => "unknown_addon",
            Self::ManifestChanged { .. } => "manifest_changed",
            Self::NotAsked(_) => "not_asked",
            Self::Unavailable(_) => dn_sync_engine::node_wire::UNAVAILABLE,
        }
    }

    /// The sentence sent with the code: none for `unavailable`, whose cause is logged only.
    pub fn wire_detail(&self) -> Option<String> {
        match self {
            Self::Unavailable(_) => None,
            other => Some(other.to_string()),
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "the consent isn't in its one signed form: {why}"),
            Self::WrongNode => f.write_str("the consent was signed for another Node"),
            Self::NotAMember => {
                f.write_str("the device that signed it isn't a member of the group")
            }
            Self::NotADesktop => f.write_str("only a desktop can sign an add-on's consent"),
            Self::BadSignature => f.write_str("the signature doesn't match the signing device"),
            Self::BeforePairing {
                signed_at,
                added_at,
            } => write!(
                f,
                "it was signed at {signed_at} (Unix ms), before the device joined at {added_at}"
            ),
            Self::Clock { signed_at, now_ms } => write!(
                f,
                "it was signed at {signed_at} (Unix ms) and the Node's clock says {now_ms}: more \
                 than 10 minutes apart"
            ),
            Self::UnknownAddon(id) => write!(f, "the add-on `{id}` isn't in this Node's build"),
            Self::ManifestChanged { signed, running } => {
                write!(f, "it was given for {signed}, and the Node runs {running}")
            }
            Self::NotAsked(what) => write!(f, "{what}, which the add-on doesn't ask for"),
            Self::Unavailable(e) => write!(f, "the Node's device list can't be read: {e}"),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<signed::Refusal> for Refusal {
    fn from(r: signed::Refusal) -> Self {
        match r {
            signed::Refusal::Malformed(why) => Self::Malformed(why),
            signed::Refusal::WrongNode => Self::WrongNode,
            signed::Refusal::NotAMember => Self::NotAMember,
            // Only a desktop may sign a consent.
            signed::Refusal::SignerKind(_) => Self::NotADesktop,
            signed::Refusal::BadSignature => Self::BadSignature,
            signed::Refusal::BeforePairing {
                signed_at,
                added_at,
            } => Self::BeforePairing {
                signed_at,
                added_at,
            },
            signed::Refusal::Clock { signed_at, now_ms } => Self::Clock { signed_at, now_ms },
            signed::Refusal::Unavailable(e) => Self::Unavailable(e),
        }
    }
}

impl VerifyCtx<'_> {
    fn envelope(&self) -> signed::Ctx<'_> {
        signed::Ctx {
            node: self.node,
            devices: self.devices,
            now_ms: self.now_ms,
        }
    }
}

/// Steps 1 to 6 of ADR-0014 §6a, in order: the first that fails is the refusal.
pub fn verify_consent(
    message: &[u8],
    signature: &[u8],
    ctx: &VerifyCtx<'_>,
) -> Result<Verified, Refusal> {
    let (e, m) = signed::verify::<AddonConsent>(message, signature, &ctx.envelope())?;
    let manifest = ctx
        .addons
        .iter()
        .find(|a| a.id == m.addon)
        .ok_or_else(|| Refusal::UnknownAddon(m.addon.to_string()))?;
    if manifest.version != m.version || manifest_sha256(manifest) != m.manifest_sha256 {
        return Err(Refusal::ManifestChanged {
            signed: format!("version {} ({})", m.version, hex(&m.manifest_sha256)),
            running: format!(
                "version {} ({})",
                manifest.version,
                hex(&manifest_sha256(manifest))
            ),
        });
    }
    let requests: Vec<_> = manifest
        .permissions
        .iter()
        .map(|r| (permission_request_sha256(manifest.api_major, r), r))
        .collect();
    for (permission, p) in &m.permissions {
        let Some((_, r)) = requests.iter().find(|(h, _)| *h == p.request_sha256) else {
            return Err(Refusal::NotAsked(format!(
                "it decides {} for the request {}",
                permission.as_str(),
                hex(&p.request_sha256)
            )));
        };
        // The hash fixes the request's kind: a permission named otherwise is malformed.
        if r.permission() != *permission {
            return Err(Refusal::Malformed(format!(
                "it names {} for the request {}, which asks for {}",
                permission.as_str(),
                hex(&p.request_sha256),
                r.permission().as_str()
            )));
        }
    }
    for o in &m.origins {
        if !requests
            .iter()
            .any(|(h, r)| *h == o.request_sha256 && declares(r, &o.origin))
        {
            return Err(Refusal::NotAsked(format!(
                "it lets the add-on read {} through the request {}",
                o.origin,
                hex(&o.request_sha256)
            )));
        }
    }
    Ok(Verified {
        consent: SignedConsent {
            plugin: m.addon.clone(),
            signer: e.signer.to_hex(),
            signed_at: e.signed_at,
            version: m.version.clone(),
            manifest_sha256: m.manifest_sha256,
            nonce: e.nonce,
            replaces: e.replaces,
            message: message.to_vec(),
            signature: signature.to_vec(),
        },
        grants: m.grants(),
    })
}

/// A stored consent, checked again at load (ADR-0014 §6a, "What the Node stores, and how it
/// loads"): its message in its one form and for this row's add-on, `node` this Node, the
/// signer a current desktop member, the signature strict and `signed_at` not before the
/// signer joined. The clock and the running manifest aren't checked: `load` keeps only the
/// permissions whose requests are unchanged. Only `message` and `signature` are read; the
/// row's other columns grant nothing. Uses `ctx.node` and `ctx.devices` only.
pub fn verify_stored(row: &StoredConsent, ctx: &VerifyCtx<'_>) -> Result<SignedGrants, Refusal> {
    let opened = signed::open_envelope::<AddonConsent>(&row.message)?;
    signed::check_signer::<AddonConsent>(
        &opened.envelope,
        &row.message,
        &row.signature,
        &ctx.envelope(),
    )?;
    let (_, m) = opened.payload::<AddonConsent>()?;
    if m.addon != row.plugin {
        return Err(Refusal::Malformed(format!(
            "it's stored for `{}`, and its message is for `{}`",
            row.plugin, m.addon
        )));
    }
    Ok(m.grants())
}

/// The consent's own fields, read: what's signed beside the envelope.
pub struct Payload {
    addon: PluginId,
    version: String,
    manifest_sha256: [u8; 32],
    enabled: bool,
    permissions: Vec<(Permission, SignedPermission)>,
    origins: Vec<SignedOrigin>,
}

impl Payload {
    fn grants(&self) -> SignedGrants {
        SignedGrants {
            plugin: self.addon.clone(),
            enabled: self.enabled,
            permissions: self.permissions.iter().map(|(_, p)| p.clone()).collect(),
            origins: self.origins.clone(),
        }
    }
}

/// The consent's own fields as they're written: exactly these, none missing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    addon: PluginId,
    version: String,
    manifest_sha256: String,
    enabled: bool,
    permissions: Vec<PermissionWire>,
    origins: Vec<OriginWire>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermissionWire {
    permission: Permission,
    request_sha256: String,
    allowed: bool,
    scope: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginWire {
    origin: OriginId,
    request_sha256: String,
    /// Written, `false` when the person didn't allow this service's content to go to a
    /// cloud model (ADR-0022 Amendment A).
    cloud: bool,
}

/// Step 1, the consent's own part: every hex string lowercase, no permission (by
/// `request_sha256`) or origin twice, each scope of its permission's form.
fn parse_payload(fields: serde_json::Value) -> Result<Payload, String> {
    let w: Wire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
    let mut permissions: Vec<(Permission, SignedPermission)> = Vec::new();
    for p in w.permissions {
        let request_sha256 = lower_hex::<32>(&p.request_sha256, "a request_sha256")?;
        if permissions
            .iter()
            .any(|(_, q)| q.request_sha256 == request_sha256)
        {
            return Err(format!("the request {} is decided twice", p.request_sha256));
        }
        let scope = parse_scope_for(p.permission, &p.scope).map_err(|e| e.0)?;
        permissions.push((
            p.permission,
            SignedPermission {
                request_sha256,
                allowed: p.allowed,
                scope,
            },
        ));
    }
    let mut origins: Vec<SignedOrigin> = Vec::new();
    for o in w.origins {
        let request_sha256 = lower_hex::<32>(&o.request_sha256, "a request_sha256")?;
        if origins.iter().any(|x| x.origin == o.origin) {
            return Err(format!("the origin {} is listed twice", o.origin));
        }
        origins.push(SignedOrigin {
            origin: o.origin,
            request_sha256,
            cloud: o.cloud,
        });
    }
    Ok(Payload {
        addon: w.addon,
        version: w.version,
        manifest_sha256: lower_hex(&w.manifest_sha256, "manifest_sha256")?,
        enabled: w.enabled,
        permissions,
        origins,
    })
}

/// `bytes` as lowercase hex, the form every hash and nonce is signed in.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Consents for the hosts' own tests (the Node's, through `test-util`).
#[cfg(any(test, feature = "test-util"))]
pub mod test_util {
    use super::*;
    use dn_plugin_api::PermissionRequest as R;
    use serde_json::Value;

    /// The nonce of [`consent_body`].
    pub const NONCE: &str = "00112233445566778899aabbccddeeff";

    /// `body`, signed by `keys`.
    pub fn signed(keys: &DeviceKeys, body: &Value) -> (Vec<u8>, [u8; 64]) {
        sign_consent(keys, body).unwrap()
    }

    pub fn request_hex(m: &PluginManifest, r: &R) -> String {
        hex(&permission_request_sha256(m.api_major, r))
    }

    /// A consent for `m` signed by `signer` for `node`, allowing memory and each other
    /// request of `m`, with no scope beyond the request's own (`chats_read` decided no).
    pub fn consent_body(
        node: DeviceId,
        signer: DeviceId,
        m: &PluginManifest,
        signed_at: i64,
    ) -> Value {
        let permissions: Vec<Value> = m
            .permissions
            .iter()
            .map(|r| {
                let (allowed, scope) = match r.permission() {
                    Permission::ChatsRead => (false, json!({"kind": "chats", "scope": "all"})),
                    Permission::Models => (true, json!({"kind": "models", "cloud": true})),
                    _ => (true, json!({"kind": "none"})),
                };
                json!({
                    "permission": r.permission(),
                    "request_sha256": request_hex(m, r),
                    "allowed": allowed,
                    "scope": scope,
                })
            })
            .collect();
        let origins: Vec<Value> = m
            .permissions
            .iter()
            .filter(|r| matches!(r, R::ToolsCall { .. }))
            .map(|r| json!({"origin": "mcp:google-gmail", "request_sha256": request_hex(m, r), "cloud": true}))
            .collect();
        json!({
            "node": node.to_hex(),
            "signer": signer.to_hex(),
            "addon": m.id,
            "version": m.version,
            "manifest_sha256": hex(&manifest_sha256(m)),
            "enabled": true,
            "permissions": permissions,
            "origins": origins,
            "signed_at": signed_at,
            "nonce": NONCE,
            "replaces": null,
        })
    }

    pub fn network(host: &str) -> R {
        R::Network {
            hosts: vec![host.into()],
        }
    }

    pub fn gmail_tools() -> R {
        R::ToolsCall {
            tools: vec!["mcp.google-gmail.*".into()],
        }
    }

    /// `diary` 1.0.0: memory, a network host, Gmail's tools and chats.
    pub fn diary() -> PluginManifest {
        PluginManifest::new(PluginId::new("diary").unwrap(), "Diary", "1.0.0")
            .with_permission(R::Memory)
            .with_permission(network("api.example.com"))
            .with_permission(gmail_tools())
            .with_permission(R::ChatsRead)
    }
}
