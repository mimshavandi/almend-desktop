//! Connect on the Node (ADR-0014 §6a, ADR-0018 §5, design note "Connect on the Node"): the
//! signed messages a paired desktop sends a Node, one code for both ends.
//!
//! - [`server`]: `dn-connect-server v1`, add a catalogue server for the Node;
//! - [`remove`]: `dn-connect-remove v1`, remove one;
//! - [`store`]: what the Node keeps of the servers it was given, and applying a message to it;
//! - [`signin`]: `dn-connect-signin v1`, start the Node's own sign-in, and
//!   `dn-connect-callback v1`, the browser's answer, sealed to the Node.
//!
//! Each is a kind of signed message on the envelope in [`dn_sync::signed`]: the signer, the
//! node, the time and the nonce are the envelope's, and the checks the envelope runs come
//! first. This crate adds each kind's own fields and checks. Storing and running what was
//! verified is the Node's, with two rules:
//!
//! - **Every kind goes through [`dn_sync::signed::apply`]**, which records the nonce and
//!   checks `replaces` and the signer's membership in the transaction that writes. A
//!   verified message that skips it can be replayed.
//! - **A callback is checked by [`signin::check_callback`] inside the transaction that deletes
//!   its pending sign-in**, so it is used once.

pub mod remove;
pub mod server;
pub mod signin;
pub mod store;

/// The tool server a verified entry is on a Node: its address and scopes from the entry, a
/// sign-in that registers itself, and the tokens under `mcp.<id>.oauth` in the Node's own
/// secret store.
pub fn mcp_config(entry: &dn_tools::catalogue::Entry) -> dn_tools::McpServerConfig {
    let mut cfg = dn_tools::McpServerConfig::http(entry.id.clone(), entry.server.url.clone());
    cfg.display_name = Some(entry.service.clone());
    if let dn_tools::McpTransport::StreamableHttp { oauth, .. } = &mut cfg.transport {
        *oauth = Some(dn_tools::OAuthSettings {
            credential_secret_id: oauth_secret_id(&entry.id),
            scopes: entry.scopes.clone(),
            client_id: None,
            client_secret_id: None,
            // The authorization and token endpoints must be https on the host of the signed
            // server address: the OAuth library refuses sign-in, token use and revocation
            // anywhere else (a server's own metadata can't send the grant elsewhere).
            // (An address that isn't https can't be in a catalogue that parses; if one got
            // here, the empty host matches nothing and sign-in is refused.)
            auth_hosts: vec![server_host(&entry.server.url).unwrap_or_default()],
        });
    }
    cfg
}

/// The host of an https address, lowercase; none for anything else.
pub fn server_host(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    (!authority.is_empty() && !authority.contains(['@', ':']))
        .then(|| authority.to_ascii_lowercase())
}

/// Where a server's tokens are kept in the Node's secret store.
pub fn oauth_secret_id(server: &str) -> String {
    format!("mcp.{server}.oauth")
}

/// The public key the owner signs the Connect catalogue with, as this build pins it: the
/// same file the desktop app compiles in, so both ends trust one key. `None` until the owner
/// has made one; a Node then refuses every server message, and says so.
pub fn pinned_catalogue_key() -> Result<Option<[u8; 32]>, dn_tools::catalogue::CatalogueError> {
    dn_tools::catalogue::parse_public_key(include_str!(
        "../../../apps/desktop/connect/catalogue.pub"
    ))
}

/// The most any Connect message may be: 16 KiB, the most an inner call over the Relay may
/// be (ADR-0016), so one is accepted or refused the same on the direct route and the Relay.
pub const MAX_MESSAGE: usize = 16 * 1024;

/// The catalogue a server message embeds may fill at most this much of [`MAX_MESSAGE`]
/// (75%): a test fails when the shipped catalogue grows past it, so the message that carries
/// it is made smaller or the cap raised before a release can't be sent.
pub const MAX_EMBEDDED_PERCENT: usize = 75;

use dn_sync::identity::DeviceId;
use dn_sync::signed;
use serde_json::{Map, Value, json};

/// Why a Connect message was refused, with its code on the paired channel. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// One of the envelope's checks (steps 1 to 4 of "What the Node checks").
    Envelope(signed::Refusal),
    /// The embedded catalogue's signature doesn't check with the pinned key.
    CatalogueSignature,
    /// The embedded catalogue can't be read or is invalid.
    Catalogue(String),
    /// Its serial is below the one the Node last applied.
    OldCatalogue { serial: u64, last: u64 },
    /// No entry with this id in the catalogue.
    UnknownEntry(String),
    /// The entry is no longer reviewed.
    NotReviewed(String),
    /// Not on a Node yet; says what.
    Unsupported(String),
    /// A field has a shape the kind doesn't allow; says which.
    Invalid(String),
    /// The sealed callback isn't the one the signed message names.
    SealedMismatch,
    /// A callback for a sign-in this Node didn't start, started by another desktop, for
    /// another server, or not at its redirect address.
    WrongSignin,
    /// The sign-in ran out of time.
    SigninExpired,
    /// The callback's `state` isn't the sign-in's.
    BadState,
}

impl Refusal {
    /// The refusal code on the paired channel.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Envelope(r) => match r {
                signed::Refusal::Malformed(_) => "malformed",
                signed::Refusal::WrongNode => "wrong_node",
                signed::Refusal::NotAMember => "not_a_member",
                signed::Refusal::SignerKind(_) => "not_a_desktop",
                signed::Refusal::BadSignature => "bad_signature",
                signed::Refusal::BeforePairing { .. } => "before_pairing",
                signed::Refusal::Clock { .. } => "clock",
                signed::Refusal::Unavailable(_) => dn_sync::transport::UNAVAILABLE,
            },
            Self::CatalogueSignature => "catalogue_signature",
            Self::Catalogue(_) => "catalogue",
            Self::OldCatalogue { .. } => "old_catalogue",
            Self::UnknownEntry(_) => "unknown_entry",
            Self::NotReviewed(_) => "not_reviewed",
            Self::Unsupported(_) => "unsupported",
            Self::Invalid(_) => "malformed",
            Self::SealedMismatch => "sealed_mismatch",
            Self::WrongSignin => "wrong_signin",
            Self::SigninExpired => "signin_expired",
            Self::BadState => "bad_state",
        }
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Envelope(r) => r.fmt(f),
            Self::CatalogueSignature => {
                f.write_str("the catalogue's signature doesn't match the key this Node trusts")
            }
            Self::Catalogue(why) => write!(f, "the catalogue can't be used: {why}"),
            Self::OldCatalogue { serial, last } => write!(
                f,
                "the catalogue's serial {serial} is below the {last} this Node already applied"
            ),
            Self::UnknownEntry(id) => write!(f, "the catalogue has no entry `{id}`"),
            Self::NotReviewed(id) => write!(f, "the entry `{id}` is no longer reviewed"),
            Self::Unsupported(what) => write!(f, "{what} isn't available on a Node yet"),
            Self::Invalid(why) => write!(f, "{why}"),
            Self::SealedMismatch => {
                f.write_str("the sealed callback isn't the one the message was signed for")
            }
            Self::WrongSignin => f.write_str(
                "the callback isn't for a sign-in this Node started for that desktop, server and address",
            ),
            Self::SigninExpired => f.write_str("the sign-in took too long; start it again"),
            Self::BadState => f.write_str("the callback's state isn't the sign-in's"),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<signed::Refusal> for Refusal {
    fn from(r: signed::Refusal) -> Self {
        Self::Envelope(r)
    }
}

/// The envelope's fields as the sender writes them, for a kind's own fields to be added.
pub(crate) fn envelope(
    node: DeviceId,
    signer: DeviceId,
    signed_at: i64,
    nonce: [u8; 16],
    replaces: Option<[u8; 16]>,
) -> Map<String, Value> {
    let Value::Object(m) = json!({
        "node": node.to_hex(),
        "signer": signer.to_hex(),
        "signed_at": signed_at,
        "nonce": hex(&nonce),
        "replaces": replaces.map(|r| hex(&r)),
    }) else {
        unreachable!("a JSON object literal")
    };
    m
}

/// Lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A tool server id: 1 to 64 of `a-z`, `0-9`, `-` and `_`, as the app's own.
pub(crate) fn check_server_id(id: &str) -> Result<(), Refusal> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    ok.then_some(())
        .ok_or_else(|| Refusal::Invalid("a server id is 1 to 64 of a-z, 0-9, - and _".into()))
}

#[cfg(test)]
mod tests;

/// What the executor is told about the tools of a verified server: the entry's rules (a tool
/// is never less strict than the entry says; "only listed tools" turns the rest off) and the
/// tools the person turned off. Read from the verified entry and message, never from columns.
/// Annotations are not trusted (as on the desktop for a server the person added), so every
/// tool asks unless its level says otherwise; a Node runs no tool without an answer anyway.
pub fn tool_overrides(
    v: &server::Verified,
    caps: &[dn_tools::McpCapability],
) -> std::collections::HashMap<String, dn_tools::capability::CapabilityOverride> {
    let rules = v.entry.tool_rules();
    let mut out = std::collections::HashMap::new();
    for cap in caps.iter().filter(|c| c.server_id == v.entry.id) {
        let mut ov = dn_tools::capability::CapabilityOverride::default();
        if v.tools_off.contains(&cap.tool_name) {
            ov.disabled = true;
        }
        match rules.tool(&cap.tool_name) {
            Some(t) => {
                let seeded = dn_tools::capability::seed_risk(&cap.hints, false);
                if t.risk > seeded {
                    ov.risk = Some(t.risk);
                }
                if t.approval_required {
                    ov.approval_required = true;
                }
            }
            None if rules.only_listed => ov.disabled = true,
            None => {}
        }
        if ov.approval_required
            && let Some(r) = ov.risk
        {
            ov.risk = Some(dn_tools::capability::floored_risk(true, r));
        }
        out.insert(cap.spec.id.clone(), ov);
    }
    out
}
