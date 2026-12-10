//! An add-on's consent signed on a paired desktop (ADR-0014 §6a): checking a received one
//! (steps 1 to 6 of "What the Node checks", each with its refusal code), and checking a
//! stored one again at every load. Steps 7 and 8 are `dn_addons::consent::apply_consent`'s.

use dn_addons::consent::{SignedConsent, StoredConsent};
use dn_addons::load::{SignedGrants, SignedOrigin, SignedPermission, declares, parse_scope_for};
use dn_core::origin::OriginId;
use dn_plugin_api::{
    Permission, PluginId, PluginManifest, canonical_json, manifest_sha256,
    permission_request_sha256,
};
use dn_store::Connection;
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::identity::{DeviceId, DeviceKeys};
use serde::{Deserialize, Deserializer};

/// The label the signed bytes start with: the format and its version.
pub const LABEL: &[u8] = b"dn-addon-consent v1\n";

/// How far `signed_at` may be from the Node's clock, either way.
pub const WINDOW_MS: i64 = 10 * 60 * 1000;

/// A consent as a desktop sends it in `AddonConsent`: the label and `body` (the signed
/// fields, ADR-0014 §6a "What's signed") in canonical JSON, and its Ed25519 signature by
/// `keys`. Fails if `body` has no canonical form (a fraction, an integer beyond 2^53 − 1).
/// The desktop's half: no `dn` command signs a consent (a Node's terminal can't grant), so
/// only the tests' client uses it here.
#[cfg_attr(not(test), allow(dead_code))]
pub fn sign_consent(
    keys: &DeviceKeys,
    body: &serde_json::Value,
) -> Result<(Vec<u8>, [u8; 64]), String> {
    let mut message = LABEL.to_vec();
    message.extend(canonical_json(body).map_err(|e| e.message)?);
    let signature = keys.sign(&message);
    Ok((message, signature))
}

/// What a check needs from the Node.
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
            Self::Unavailable(_) => dn_sync::transport::UNAVAILABLE,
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

/// Steps 1 to 6 of ADR-0014 §6a, in order: the first that fails is the refusal.
pub fn verify_consent(
    message: &[u8],
    signature: &[u8],
    ctx: &VerifyCtx<'_>,
) -> Result<Verified, Refusal> {
    let m = parse(message)?;
    check_signer(&m, message, signature, ctx)?;
    if (i128::from(m.signed_at) - i128::from(ctx.now_ms)).abs() > i128::from(WINDOW_MS) {
        return Err(Refusal::Clock {
            signed_at: m.signed_at,
            now_ms: ctx.now_ms,
        });
    }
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
            signer: m.signer.to_hex(),
            signed_at: m.signed_at,
            version: m.version.clone(),
            manifest_sha256: m.manifest_sha256,
            nonce: m.nonce,
            replaces: m.replaces,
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
    let m = parse(&row.message)?;
    if m.addon != row.plugin {
        return Err(Refusal::Malformed(format!(
            "it's stored for `{}`, and its message is for `{}`",
            row.plugin, m.addon
        )));
    }
    check_signer(&m, &row.message, &row.signature, ctx)?;
    Ok(m.grants())
}

/// The grants of each add-on in `addons` whose stored consent holds at this load, said in
/// the log: which have consent, and which rows were refused and why. A row that fails, or
/// can't be read, grants nothing.
pub fn stored_grants(ctx: &VerifyCtx<'_>) -> Vec<SignedGrants> {
    let mut out = Vec::new();
    for a in ctx.addons {
        let row = match dn_addons::consent::signed_consent(ctx.devices, &a.id) {
            Ok(Some(row)) => row,
            Ok(None) => continue,
            Err(e) => {
                eprintln!(
                    "dn node: add-on {} is allowed nothing: its consent can't be read ({e})",
                    a.name
                );
                continue;
            }
        };
        match verify_stored(&row, ctx) {
            Ok(grants) => {
                eprintln!(
                    "dn node: add-on {} has the consent device {} signed at {} (Unix ms)",
                    a.name, row.signer, row.signed_at
                );
                out.push(grants);
            }
            Err(why) => eprintln!(
                "dn node: add-on {} is allowed nothing: its stored consent was refused ({}): {why}",
                a.name,
                why.code()
            ),
        }
    }
    out
}

/// Steps 2 and 3.
fn check_signer(
    m: &Message,
    message: &[u8],
    signature: &[u8],
    ctx: &VerifyCtx<'_>,
) -> Result<(), Refusal> {
    if m.node != ctx.node {
        return Err(Refusal::WrongNode);
    }
    let device = DeviceList::get(ctx.devices, m.signer)
        .map_err(|e| Refusal::Unavailable(e.to_string()))?
        .filter(|d| d.is_member())
        .ok_or(Refusal::NotAMember)?;
    if device.kind != DeviceKind::Desktop {
        return Err(Refusal::NotADesktop);
    }
    device
        .keys
        .verify_strict(message, signature)
        .map_err(|_| Refusal::BadSignature)?;
    if m.signed_at < device.added_at {
        return Err(Refusal::BeforePairing {
            signed_at: m.signed_at,
            added_at: device.added_at,
        });
    }
    Ok(())
}

/// The signed fields, read.
struct Message {
    node: DeviceId,
    signer: DeviceId,
    addon: PluginId,
    version: String,
    manifest_sha256: [u8; 32],
    enabled: bool,
    permissions: Vec<(Permission, SignedPermission)>,
    origins: Vec<SignedOrigin>,
    signed_at: i64,
    nonce: [u8; 16],
    replaces: Option<[u8; 16]>,
}

impl Message {
    fn grants(&self) -> SignedGrants {
        SignedGrants {
            plugin: self.addon.clone(),
            enabled: self.enabled,
            permissions: self.permissions.iter().map(|(_, p)| p.clone()).collect(),
            origins: self.origins.clone(),
        }
    }
}

/// The signed fields as they're written: exactly these, none missing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    node: String,
    signer: String,
    addon: PluginId,
    version: String,
    manifest_sha256: String,
    enabled: bool,
    permissions: Vec<PermissionWire>,
    origins: Vec<OriginWire>,
    signed_at: i64,
    nonce: String,
    /// Present, and `null` or a nonce.
    #[serde(deserialize_with = "present")]
    replaces: Option<String>,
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

/// With `deserialize_with`, serde doesn't take a missing field as `None`: `replaces` must be
/// written, as `null` when the desktop was shown no nonce.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(d)
}

/// Step 1.
/// The most a consent message may be. A real one is a few KiB (a handful of requests); the
/// cap keeps a member who has no valid signature from making the Node parse megabytes.
pub const MAX_MESSAGE: usize = 64 * 1024;

fn parse(message: &[u8]) -> Result<Message, Refusal> {
    if message.len() > MAX_MESSAGE {
        return Err(Refusal::Malformed(format!(
            "it's {} bytes; the most is {MAX_MESSAGE}",
            message.len()
        )));
    }
    let bad = |why: String| Refusal::Malformed(why);
    let body = message
        .strip_prefix(LABEL)
        .ok_or_else(|| bad("it doesn't start with `dn-addon-consent v1` and a newline".into()))?;
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| bad(format!("it isn't one JSON value: {e}")))?;
    if !value.is_object() {
        return Err(bad("it isn't a JSON object".into()));
    }
    // Written again, the same bytes: no whitespace, keys in order, no key twice, integers
    // only and none beyond 2^53 − 1.
    let again = canonical_json(&value).map_err(|e| bad(e.message))?;
    if again != body {
        return Err(bad("it isn't in canonical JSON".into()));
    }
    let w: Wire = serde_json::from_value(value).map_err(|e| bad(e.to_string()))?;
    let mut permissions: Vec<(Permission, SignedPermission)> = Vec::new();
    for p in w.permissions {
        let request_sha256 = lower_hex::<32>(&p.request_sha256, "a request_sha256")?;
        if permissions
            .iter()
            .any(|(_, q)| q.request_sha256 == request_sha256)
        {
            return Err(bad(format!(
                "the request {} is decided twice",
                p.request_sha256
            )));
        }
        let scope = parse_scope_for(p.permission, &p.scope).map_err(|e| bad(e.0))?;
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
            return Err(bad(format!("the origin {} is listed twice", o.origin)));
        }
        origins.push(SignedOrigin {
            origin: o.origin,
            request_sha256,
            cloud: o.cloud,
        });
    }
    Ok(Message {
        node: DeviceId(lower_hex(&w.node, "node")?),
        signer: DeviceId(lower_hex(&w.signer, "signer")?),
        addon: w.addon,
        version: w.version,
        manifest_sha256: lower_hex(&w.manifest_sha256, "manifest_sha256")?,
        enabled: w.enabled,
        permissions,
        origins,
        signed_at: w.signed_at,
        nonce: lower_hex(&w.nonce, "nonce")?,
        replaces: w
            .replaces
            .as_deref()
            .map(|r| lower_hex(r, "replaces"))
            .transpose()?,
    })
}

/// Exactly `N` bytes as `2N` lowercase hex digits.
fn lower_hex<const N: usize>(text: &str, what: &str) -> Result<[u8; N], Refusal> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let refused = || Refusal::Malformed(format!("{what} isn't {} lowercase hex digits", N * 2));
    let raw = text.as_bytes();
    if raw.len() != N * 2 {
        return Err(refused());
    }
    let mut out = [0u8; N];
    for (i, byte) in out.iter_mut().enumerate() {
        let (hi, lo) = (digit(raw[i * 2]), digit(raw[i * 2 + 1]));
        *byte = (hi.ok_or_else(refused)? << 4) | lo.ok_or_else(refused)?;
    }
    Ok(out)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use dn_plugin_api::PermissionRequest as R;
    use dn_store::MigrationSet;
    use serde_json::{Value, json};

    /// The Node's clock in these tests.
    const NOW: i64 = 1_000_000_000;
    /// When the laptop and the phone joined.
    const ADDED: i64 = 1_000;
    const NONCE: &str = "00112233445566778899aabbccddeeff";

    /// `body`, signed by `keys`.
    pub(crate) fn signed(keys: &DeviceKeys, body: &Value) -> (Vec<u8>, [u8; 64]) {
        sign_consent(keys, body).unwrap()
    }

    pub(crate) fn request_hex(m: &PluginManifest, r: &R) -> String {
        hex(&permission_request_sha256(m.api_major, r))
    }

    /// A consent for `m` signed by `signer` for `node`, allowing memory and each other
    /// request of `m`, with no scope beyond the request's own (`chats_read` decided no).
    pub(crate) fn consent_body(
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

    pub(crate) fn network(host: &str) -> R {
        R::Network {
            hosts: vec![host.into()],
        }
    }

    pub(crate) fn gmail_tools() -> R {
        R::ToolsCall {
            tools: vec!["mcp.google-gmail.*".into()],
        }
    }

    /// `twin` 1.0.0: memory, a network host, Gmail's tools and chats.
    pub(crate) fn twin() -> PluginManifest {
        PluginManifest::new(PluginId::new("twin").unwrap(), "Twin", "1.0.0")
            .with_permission(R::Memory)
            .with_permission(network("api.example.com"))
            .with_permission(gmail_tools())
            .with_permission(R::ChatsRead)
    }

    struct World {
        conn: Connection,
        node: DeviceKeys,
        laptop: DeviceKeys,
        phone: DeviceKeys,
        addons: Vec<PluginManifest>,
    }

    impl World {
        fn new() -> Self {
            let conn = dn_store::open_in_memory(&[
                MigrationSet::new("sync", dn_sync::migrations()),
                MigrationSet::new("app_addons", dn_addons::store::migrations()),
            ])
            .unwrap();
            let node = DeviceKeys::generate().unwrap();
            let laptop = DeviceKeys::generate().unwrap();
            let phone = DeviceKeys::generate().unwrap();
            DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 0).unwrap();
            DeviceList::add(
                &conn,
                &laptop.public(),
                "Laptop",
                DeviceKind::Desktop,
                None,
                ADDED,
            )
            .unwrap();
            DeviceList::add(
                &conn,
                &phone.public(),
                "Phone",
                DeviceKind::Phone,
                None,
                ADDED,
            )
            .unwrap();
            Self {
                conn,
                node,
                laptop,
                phone,
                addons: vec![twin()],
            }
        }

        fn ctx(&self) -> VerifyCtx<'_> {
            VerifyCtx {
                node: self.node.id(),
                devices: &self.conn,
                now_ms: NOW,
                addons: &self.addons,
            }
        }

        /// The laptop's consent for twin, five seconds old.
        fn body(&self) -> Value {
            consent_body(
                self.node.id(),
                self.laptop.id(),
                &self.addons[0],
                NOW - 5_000,
            )
        }

        fn check(&self, keys: &DeviceKeys, body: &Value) -> Result<Verified, Refusal> {
            let (m, s) = signed(keys, body);
            verify_consent(&m, &s, &self.ctx())
        }
    }

    /// A change to a message's fields.
    type Edit<'a> = Box<dyn Fn(&mut Value) + 'a>;

    fn code<T>(r: Result<T, Refusal>) -> Option<&'static str> {
        match r {
            Ok(_) => None,
            Err(e) => Some(e.code()),
        }
    }

    #[test]
    fn a_consent_from_a_current_desktop_passes_with_what_it_signed() {
        let w = World::new();
        let (m, s) = signed(&w.laptop, &w.body());
        let v = verify_consent(&m, &s, &w.ctx()).unwrap();
        let twin = &w.addons[0];
        assert_eq!(
            v.consent,
            SignedConsent {
                plugin: twin.id.clone(),
                signer: w.laptop.id().to_hex(),
                signed_at: NOW - 5_000,
                version: "1.0.0".into(),
                manifest_sha256: manifest_sha256(twin),
                nonce: 0x00112233445566778899aabbccddeeff_u128.to_be_bytes(),
                replaces: None,
                message: m.clone(),
                signature: s.to_vec(),
            }
        );
        let g = &v.grants;
        assert!(g.enabled && g.plugin == twin.id);
        assert_eq!(g.permissions.len(), 4);
        assert_eq!(
            g.permissions[0],
            SignedPermission {
                request_sha256: permission_request_sha256(twin.api_major, &R::Memory),
                allowed: true,
                scope: dn_addons::load::SignedScope::None,
            }
        );
        assert!(!g.permissions[3].allowed);
        assert_eq!(
            g.origins,
            vec![SignedOrigin {
                origin: OriginId::mcp("google-gmail").unwrap(),
                request_sha256: permission_request_sha256(twin.api_major, &gmail_tools()),
                cloud: true,
            }]
        );
        // A `replaces` naming the last nonce is read too.
        let mut next = w.body();
        next["replaces"] = json!(NONCE);
        next["nonce"] = json!("ffeeddccbbaa99887766554433221100");
        let v = w.check(&w.laptop, &next).unwrap();
        assert_eq!(
            v.consent.replaces,
            Some(0x00112233445566778899aabbccddeeff_u128.to_be_bytes())
        );
        // And it's what `apply_consent` stores.
        dn_addons::consent::apply_consent(
            &w.conn,
            &verify_consent(&m, &s, &w.ctx()).unwrap().consent,
            NOW,
            || true,
        )
        .unwrap();
    }

    /// Each check in the ADR's order, from a message that fails every one: fixing one at a
    /// time reports the next, so a message failing two checks reports the earlier.
    #[test]
    fn every_refusal_comes_in_the_adrs_order() {
        let w = World::new();
        let stranger = DeviceKeys::generate().unwrap();
        let mut b = w.body();
        b["node"] = json!(stranger.id().to_hex());
        b["signer"] = json!(stranger.id().to_hex());
        b["signed_at"] = json!(ADDED - 1);
        b["addon"] = json!("brief");
        b["version"] = json!("0.9.0");
        b["permissions"][0]["request_sha256"] = json!(request_hex(&w.addons[0], &R::Notify));

        // 1. Not canonical: a space after the object.
        let (mut m, _) = signed(&w.laptop, &b);
        m.push(b' ');
        let s = w.laptop.sign(&m);
        assert_eq!(code(verify_consent(&m, &s, &w.ctx())), Some("malformed"));
        // 2. Another Node.
        assert_eq!(code(w.check(&w.laptop, &b)), Some("wrong_node"));
        b["node"] = json!(w.node.id().to_hex());
        // 3. Not in the device list.
        assert_eq!(code(w.check(&stranger, &b)), Some("not_a_member"));
        // A phone is a member, not a desktop.
        b["signer"] = json!(w.phone.id().to_hex());
        assert_eq!(code(w.check(&w.phone, &b)), Some("not_a_desktop"));
        // The laptop, signed by another key.
        b["signer"] = json!(w.laptop.id().to_hex());
        assert_eq!(code(w.check(&stranger, &b)), Some("bad_signature"));
        // Signed before the laptop joined (and far from the Node's clock).
        assert_eq!(code(w.check(&w.laptop, &b)), Some("before_pairing"));
        // 4. After it joined, but more than ten minutes ago.
        b["signed_at"] = json!(NOW - WINDOW_MS - 1);
        assert_eq!(code(w.check(&w.laptop, &b)), Some("clock"));
        b["signed_at"] = json!(NOW - 5_000);
        // 5. An add-on the Node doesn't have, then another version of one it has.
        assert_eq!(code(w.check(&w.laptop, &b)), Some("unknown_addon"));
        b["addon"] = json!("twin");
        assert_eq!(code(w.check(&w.laptop, &b)), Some("manifest_changed"));
        b["version"] = json!("1.0.0");
        // 6. A permission for a request the manifest doesn't make.
        assert_eq!(code(w.check(&w.laptop, &b)), Some("not_asked"));
        assert_eq!(code(w.check(&w.laptop, &w.body())), None);
    }

    /// The per-origin cloud flag is part of what's signed (ADR-0022 Amendment A): the same
    /// consent with the flag flipped after signing fails verification, and one signed with
    /// `false` reads back as no cloud consent.
    #[test]
    fn an_origins_cloud_flag_is_signed() {
        let w = World::new();
        let (m, s) = signed(&w.laptop, &w.body());
        let v = verify_consent(&m, &s, &w.ctx()).unwrap();
        assert!(v.grants.origins.iter().all(|o| o.cloud));
        let text = String::from_utf8(m.clone()).unwrap();
        assert!(text.contains(r#""cloud":true"#));
        // Flipped after signing (the Models scope has its own `cloud`, so flip the origin's).
        let at = text.find(r#""origins""#).unwrap();
        let (head, tail) = text.split_at(at);
        let flipped = format!(
            "{head}{}",
            tail.replacen(r#""cloud":true"#, r#""cloud":false"#, 1)
        );
        assert_ne!(flipped, text);
        assert_eq!(
            code(verify_consent(flipped.as_bytes(), &s, &w.ctx())),
            Some("bad_signature")
        );
        // Signed as false: it verifies, and grants no cloud for that origin.
        let mut b = w.body();
        b["origins"][0]["cloud"] = json!(false);
        let v = w.check(&w.laptop, &b).unwrap();
        assert!(v.grants.origins.iter().all(|o| !o.cloud));
    }

    /// Both edges: exactly ten minutes either way passes, a millisecond more and anything
    /// beyond is `clock`, with both times in the detail.
    #[test]
    fn the_clock_window_is_ten_minutes_either_way() {
        let w = World::new();
        const DAY: i64 = 86_400_000;
        for (at, ok) in [
            (NOW, true),
            (NOW - WINDOW_MS, true),
            (NOW + WINDOW_MS, true),
            (NOW - WINDOW_MS + 1, true),
            (NOW + WINDOW_MS - 1, true),
            (NOW - WINDOW_MS - 1, false),
            (NOW + WINDOW_MS + 1, false),
            (NOW - 2 * WINDOW_MS, false),
            (NOW + 2 * WINDOW_MS, false),
            (NOW - DAY, false),
            (NOW + DAY, false),
            (9_007_199_254_740_991, false),
        ] {
            let mut b = w.body();
            b["signed_at"] = json!(at);
            match w.check(&w.laptop, &b) {
                Ok(_) => assert!(ok, "{at} passed"),
                Err(e) => {
                    assert!(!ok, "{at}: {e}");
                    assert_eq!(e.code(), "clock", "{at}");
                    let detail = e.wire_detail().unwrap();
                    assert!(
                        detail.contains(&NOW.to_string()) && detail.contains(&at.to_string()),
                        "both times: {detail}"
                    );
                }
            }
        }
    }

    /// A message over the cap is refused as `malformed` before anything is parsed.
    #[test]
    fn a_message_over_the_cap_is_refused_unparsed() {
        let w = World::new();
        let big = vec![b'{'; MAX_MESSAGE + 1];
        let s = w.laptop.sign(&big);
        let e = verify_consent(&big, &s, &w.ctx()).unwrap_err();
        assert_eq!(e.code(), "malformed");
        assert!(e.to_string().contains("the most is"), "{e}");
    }

    /// The hash fixes a request's kind: naming another permission for it is `malformed`,
    /// not `not_asked`, whichever permission is named.
    #[test]
    fn a_permission_named_otherwise_than_its_request_is_malformed() {
        let w = World::new();
        for (i, other) in [(1, "memory"), (0, "network"), (2, "notify"), (3, "models")] {
            let mut b = w.body();
            b["permissions"][i]["permission"] = json!(other);
            // A scope of the named kind, so only the name differs from the request.
            b["permissions"][i]["scope"] = match other {
                "models" => json!({"kind": "models", "cloud": false}),
                _ => json!({"kind": "none"}),
            };
            let e = w.check(&w.laptop, &b).unwrap_err();
            assert_eq!(e.code(), "malformed", "{other} for request {i}: {e}");
        }
    }

    /// A device list that can't be read is `unavailable`, with no detail on the wire.
    #[test]
    fn an_unreadable_device_list_is_unavailable_without_detail() {
        let w = World::new();
        let (m, s) = signed(&w.laptop, &w.body());
        w.conn.execute_batch("DROP TABLE sync_devices").unwrap();
        let e = verify_consent(&m, &s, &w.ctx()).unwrap_err();
        assert!(matches!(e, Refusal::Unavailable(_)), "{e}");
        assert_eq!(e.code(), "unavailable");
        assert_eq!(e.wire_detail(), None);
    }

    #[test]
    fn anything_but_the_one_signed_form_is_malformed() {
        let w = World::new();
        let base = w.body();
        let upper = |s: &Value| json!(s.as_str().unwrap().to_uppercase());
        let edits: Vec<(&str, Edit<'_>)> = vec![
            (
                "uppercase node",
                Box::new(|b| b["node"] = upper(&b["node"])),
            ),
            (
                "uppercase signer",
                Box::new(|b| b["signer"] = upper(&b["signer"])),
            ),
            (
                "uppercase manifest hash",
                Box::new(|b| b["manifest_sha256"] = upper(&b["manifest_sha256"])),
            ),
            (
                "uppercase nonce",
                Box::new(|b| b["nonce"] = upper(&b["nonce"])),
            ),
            (
                "uppercase replaces",
                Box::new(|b| b["replaces"] = json!(NONCE.to_uppercase())),
            ),
            (
                "uppercase request hash",
                Box::new(|b| {
                    b["permissions"][0]["request_sha256"] =
                        upper(&b["permissions"][0]["request_sha256"])
                }),
            ),
            (
                "uppercase origin's request hash",
                Box::new(|b| {
                    b["origins"][0]["request_sha256"] = upper(&b["origins"][0]["request_sha256"])
                }),
            ),
            ("short nonce", Box::new(|b| b["nonce"] = json!("0011"))),
            (
                "short node",
                Box::new(|b| b["node"] = json!(&b["node"].as_str().unwrap()[2..])),
            ),
            (
                "hex with a prefix",
                Box::new(|b| b["nonce"] = json!(format!("0x{}", &NONCE[2..]))),
            ),
            (
                "a permission twice",
                Box::new(|b| {
                    let p = b["permissions"][0].clone();
                    b["permissions"].as_array_mut().unwrap().push(p);
                }),
            ),
            (
                "a request decided yes and no",
                Box::new(|b| {
                    let mut p = b["permissions"][0].clone();
                    p["allowed"] = json!(false);
                    b["permissions"].as_array_mut().unwrap().push(p);
                }),
            ),
            (
                "an origin twice",
                Box::new(|b| {
                    let o = b["origins"][0].clone();
                    b["origins"].as_array_mut().unwrap().push(o);
                }),
            ),
            (
                "an integer beyond 2^53 - 1",
                Box::new(|b| b["signed_at"] = json!(9_007_199_254_740_992_i64)),
            ),
            (
                "a negative one",
                Box::new(|b| b["signed_at"] = json!(-9_007_199_254_740_992_i64)),
            ),
            ("a fraction", Box::new(|b| b["signed_at"] = json!(1.5))),
            (
                "a time as text",
                Box::new(|b| b["signed_at"] = json!("1000")),
            ),
            ("a field too many", Box::new(|b| b["jobs"] = json!([]))),
            (
                "a field too many in a permission",
                Box::new(|b| b["permissions"][0]["note"] = json!("x")),
            ),
            (
                "a field too many in an origin",
                Box::new(|b| b["origins"][0]["note"] = json!("x")),
            ),
            (
                "no cloud in an origin",
                Box::new(|b| {
                    b["origins"][0].as_object_mut().unwrap().remove("cloud");
                }),
            ),
            (
                "a cloud that isn't a bool",
                Box::new(|b| b["origins"][0]["cloud"] = json!("yes")),
            ),
            (
                "no replaces",
                Box::new(|b| {
                    b.as_object_mut().unwrap().remove("replaces");
                }),
            ),
            (
                "no origins",
                Box::new(|b| {
                    b.as_object_mut().unwrap().remove("origins");
                }),
            ),
            (
                "no enabled",
                Box::new(|b| {
                    b.as_object_mut().unwrap().remove("enabled");
                }),
            ),
            (
                "no scope",
                Box::new(|b| {
                    b["permissions"][0].as_object_mut().unwrap().remove("scope");
                }),
            ),
            (
                "no allowed",
                Box::new(|b| {
                    b["permissions"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("allowed");
                }),
            ),
            (
                "enabled as text",
                Box::new(|b| b["enabled"] = json!("true")),
            ),
            (
                "another permission's scope",
                Box::new(|b| {
                    b["permissions"][0]["scope"] = json!({"kind": "chats", "scope": "all"})
                }),
            ),
            (
                "a permission there isn't",
                Box::new(|b| b["permissions"][0]["permission"] = json!("teleport")),
            ),
            (
                "the manifest's name for it",
                Box::new(|b| b["permissions"][3]["permission"] = json!("chats.read")),
            ),
            (
                "an add-on id that isn't one",
                Box::new(|b| b["addon"] = json!("Twin")),
            ),
            (
                "an origin that isn't one",
                Box::new(|b| b["origins"][0]["origin"] = json!("web:x")),
            ),
            ("an array", Box::new(|b| *b = json!([b.clone()]))),
            ("a string", Box::new(|b| *b = json!("consent"))),
        ];
        for (what, edit) in edits {
            let mut b = base.clone();
            edit(&mut b);
            let (m, s) = match canonical_json(&b) {
                Ok(_) => signed(&w.laptop, &b),
                // Not writable canonically: written as serde_json does.
                Err(_) => {
                    let mut m = LABEL.to_vec();
                    m.extend(serde_json::to_vec(&b).unwrap());
                    let s = w.laptop.sign(&m);
                    (m, s)
                }
            };
            let r = verify_consent(&m, &s, &w.ctx());
            assert_eq!(code(r), Some("malformed"), "{what}");
        }

        // The bytes themselves.
        let good = String::from_utf8(signed(&w.laptop, &base).0).unwrap();
        let body = good.strip_prefix("dn-addon-consent v1\n").unwrap();
        let raw: Vec<(&str, String)> = vec![
            ("no label", body.to_string()),
            ("another version", format!("dn-addon-consent v2\n{body}")),
            ("no newline", format!("dn-addon-consent v1{body}")),
            (
                "a carriage return",
                format!("dn-addon-consent v1\r\n{body}"),
            ),
            ("a space after", format!("{good} ")),
            ("a newline after", format!("{good}\n")),
            ("a second object", format!("{good}{{}}")),
            ("a space before", format!("dn-addon-consent v1\n {body}")),
            (
                "a space after a colon",
                good.replacen("\"addon\":", "\"addon\": ", 1),
            ),
            (
                "keys out of order",
                good.replacen("{\"addon\":\"twin\",", "{", 1).replacen(
                    "\"version\"",
                    "\"addon\":\"twin\",\"version\"",
                    1,
                ),
            ),
            (
                "a key twice",
                good.replacen(
                    "{\"addon\":\"twin\",",
                    "{\"addon\":\"twin\",\"addon\":\"twin\",",
                    1,
                ),
            ),
            (
                "an escape that isn't needed",
                good.replacen("\"twin\"", "\"\\u0074win\"", 1),
            ),
            ("nothing", "dn-addon-consent v1\n".into()),
        ];
        for (what, text) in raw {
            assert_ne!(text, good, "{what} changes nothing");
            let s = w.laptop.sign(text.as_bytes());
            assert_eq!(
                code(verify_consent(text.as_bytes(), &s, &w.ctx())),
                Some("malformed"),
                "{what}"
            );
        }
    }

    #[test]
    fn only_what_the_running_manifest_asks_for_passes() {
        let w = World::new();
        let twin = &w.addons[0];
        let mut b = w.body();
        // The same version with another manifest.
        b["manifest_sha256"] = json!(hex(&[7; 32]));
        assert_eq!(code(w.check(&w.laptop, &b)), Some("manifest_changed"));
        let cases: Vec<(&str, Edit<'_>)> = vec![
            (
                "a request it doesn't make",
                Box::new(|b| {
                    b["permissions"][1]["request_sha256"] =
                        json!(request_hex(twin, &network("evil.example.com")))
                }),
            ),
            (
                "its hash under another API major",
                Box::new(|b| {
                    b["permissions"][0]["request_sha256"] = json!(hex(&permission_request_sha256(
                        twin.api_major + 1,
                        &R::Memory
                    )))
                }),
            ),
            (
                "an origin bound to a request that doesn't declare it",
                Box::new(|b| {
                    b["origins"][0]["request_sha256"] = json!(request_hex(twin, &R::Memory))
                }),
            ),
            (
                "an origin of another service",
                Box::new(|b| b["origins"][0]["origin"] = json!("mcp:elsewhere")),
            ),
            (
                "a built-in connector's origin",
                Box::new(|b| b["origins"][0]["origin"] = json!("plugin:outlook")),
            ),
            (
                "an origin bound to a request it doesn't make",
                Box::new(|b| b["origins"][0]["request_sha256"] = json!(hex(&[1; 32]))),
            ),
        ];
        for (what, edit) in cases {
            let mut b = w.body();
            edit(&mut b);
            assert_eq!(code(w.check(&w.laptop, &b)), Some("not_asked"), "{what}");
        }
    }

    /// The laptop's consent, applied as the Node does, and its stored row.
    fn applied(w: &World) -> StoredConsent {
        let v = w.check(&w.laptop, &w.body()).unwrap();
        dn_addons::consent::apply_consent(&w.conn, &v.consent, NOW, || true).unwrap();
        dn_addons::consent::signed_consent(&w.conn, &w.addons[0].id)
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_stored_consent_holds_at_load_without_the_clock_or_the_manifest() {
        let w = World::new();
        let row = applied(&w);
        let at_once = w.check(&w.laptop, &w.body()).unwrap().grants;
        // A day later, with no add-on running: the clock and the manifest aren't checked.
        let later = VerifyCtx {
            now_ms: NOW + 86_400_000,
            addons: &[],
            ..w.ctx()
        };
        assert_eq!(verify_stored(&row, &later), Ok(at_once.clone()));
        assert_eq!(stored_grants(&w.ctx()), vec![at_once]);
    }

    #[test]
    fn a_stored_consent_grants_nothing_once_its_signer_is_removed() {
        let w = World::new();
        let row = applied(&w);
        DeviceList::remove(&w.conn, w.laptop.id(), NOW).unwrap();
        assert_eq!(verify_stored(&row, &w.ctx()), Err(Refusal::NotAMember));
        assert!(stored_grants(&w.ctx()).is_empty());
    }

    #[test]
    fn a_stored_consent_signed_before_its_signer_joined_grants_nothing() {
        let w = World::new();
        let row = applied(&w);
        // As if the device list were cleared and the laptop's id paired again later.
        w.conn
            .execute(
                "UPDATE sync_devices SET added_at = ?1 WHERE id = ?2",
                (NOW, w.laptop.id().to_hex()),
            )
            .unwrap();
        assert_eq!(
            verify_stored(&row, &w.ctx()),
            Err(Refusal::BeforePairing {
                signed_at: NOW - 5_000,
                added_at: NOW
            })
        );
        assert!(stored_grants(&w.ctx()).is_empty());
    }

    /// Only `message` and `signature` count: a changed signature, another Node, or a message
    /// stored under another add-on grants nothing.
    #[test]
    fn a_stored_row_is_checked_from_its_message_alone() {
        let w = World::new();
        let row = applied(&w);
        let mut bad_sig = row.clone();
        bad_sig.signature[0] ^= 1;
        assert_eq!(
            verify_stored(&bad_sig, &w.ctx()),
            Err(Refusal::BadSignature)
        );
        let other_node = VerifyCtx {
            node: w.laptop.id(),
            ..w.ctx()
        };
        assert_eq!(verify_stored(&row, &other_node), Err(Refusal::WrongNode));
        let elsewhere = StoredConsent {
            plugin: PluginId::new("brief").unwrap(),
            ..row.clone()
        };
        assert_eq!(code(verify_stored(&elsewhere, &w.ctx())), Some("malformed"));
        // The side columns don't grant: changed, the row still grants what it signed.
        let relabelled = StoredConsent {
            signer: w.phone.id().to_hex(),
            version: "9.9.9".into(),
            signed_at: 0,
            ..row.clone()
        };
        assert!(verify_stored(&relabelled, &w.ctx()).is_ok());
    }

    struct Addon(PluginManifest);

    impl dn_plugin_api::Plugin for Addon {
        fn manifest(&self) -> &PluginManifest {
            &self.0
        }
        fn register(
            &self,
            _: &mut dn_plugin_api::Registrar,
        ) -> Result<(), dn_plugin_api::PluginError> {
            Ok(())
        }
        fn forget_conversation<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
            _: dn_core::Id,
        ) -> dn_plugin_api::BoxFuture<'a, Result<(), dn_plugin_api::PluginError>> {
            Box::pin(async { Ok(()) })
        }
        fn delete_all<'a>(
            &'a self,
            _: &'a dn_plugin_api::Host,
        ) -> dn_plugin_api::BoxFuture<'a, Result<(), dn_plugin_api::PluginError>> {
            Box::pin(async { Ok(()) })
        }
    }

    /// Whether a call needing `p` is refused for the missing permission, asked through a
    /// real `Host`.
    pub(crate) fn denied(
        grants: &dn_plugin_api::GrantsHandle,
        m: &PluginManifest,
        p: Permission,
    ) -> bool {
        use dn_plugin_api::testing::{FakeBackend, block_on};
        let host = dn_plugin_api::Host::new(
            std::sync::Arc::new(FakeBackend::new()),
            grants.clone(),
            dn_plugin_api::Caller::for_job(m, "daily", dn_core::Id::new()),
        );
        let kind = match p {
            Permission::Memory => block_on(host.memory().list()).err().map(|e| e.kind),
            Permission::Network => block_on(
                host.http()
                    .send(dn_plugin_api::HttpRequest::get("https://api.example.com/")),
            )
            .err()
            .map(|e| e.kind),
            other => panic!("no call for {other:?} here"),
        };
        kind == Some(dn_plugin_api::ErrorKind::PermissionDenied)
    }

    /// A new version that changed one request: the stored consent still holds, and `load`
    /// drops only that permission (and keeps the origin of the unchanged tools request).
    #[test]
    fn a_changed_request_drops_only_its_permission_at_load() {
        let w = World::new();
        applied(&w);
        let next = PluginManifest::new(PluginId::new("twin").unwrap(), "Twin", "1.1.0")
            .with_permission(R::Memory)
            .with_permission(network("evil.example.com"))
            .with_permission(gmail_tools())
            .with_permission(R::ChatsRead);
        for (m, network_allowed) in [(w.addons[0].clone(), true), (next, false)] {
            let ctx = VerifyCtx {
                addons: std::slice::from_ref(&m),
                ..w.ctx()
            };
            let grants = stored_grants(&ctx);
            assert_eq!(grants.len(), 1, "the row holds for {}", m.version);
            let loaded = dn_addons::load::load(
                || Some(&w.conn),
                vec![std::sync::Arc::new(Addon(m.clone()))],
                dn_addons::load::Consent::Signed(grants),
            );
            let l = &loaded[0];
            assert!(l.loaded(), "{:?}", l.not_running);
            assert!(!denied(&l.grants, &m, Permission::Memory), "{}", m.version);
            assert_eq!(
                !denied(&l.grants, &m, Permission::Network),
                network_allowed,
                "{}",
                m.version
            );
            assert_eq!(
                l.signed_origins,
                vec![dn_addons::load::GrantedOrigin {
                    origin: OriginId::mcp("google-gmail").unwrap(),
                    cloud: true
                }]
            );
        }
    }
}
