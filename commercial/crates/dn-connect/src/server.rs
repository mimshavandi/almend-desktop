// SPDX-License-Identifier: Elastic-2.0
//! `dn-connect-server v1`: a desktop adds a catalogue server for the Node (design note,
//! section 1). The message embeds the signed catalogue whole (its signature covers the whole
//! file, so one entry can't be verified alone) and names one entry; the URL, scopes, tool
//! rules and data rule come only from that entry. The desktop's own fields carry only the
//! person's choices.

use crate::{MAX_MESSAGE, Refusal, check_server_id, envelope, hex};
use dn_sync::devices::DeviceKind;
use dn_sync::identity::{DeviceId, DeviceKeys};
use dn_sync_engine::signed::{self, Ctx, Envelope, Kind, lower_hex};
use dn_tools::catalogue::{self, Entry, SignIn};
use serde::Deserialize;
use serde_json::{Value, json};

/// `dn-connect-server v1`, signed by a desktop.
pub struct ConnectServer;

impl Kind for ConnectServer {
    const LABEL: &'static str = "dn-connect-server";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = Payload;
    fn parse(fields: Value) -> Result<Payload, String> {
        let p: Payload = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        p.check()?;
        Ok(p)
    }
}

/// The kind's own fields, read.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    /// The catalogue file, as shipped.
    pub catalogue: String,
    /// Its Ed25519 signature, 128 lowercase hex digits.
    pub catalogue_sig: String,
    /// The entry in it.
    pub entry: String,
    /// The person's own client id, when the entry takes one.
    pub client_id: Option<String>,
    /// Tools the person turned off, sorted and without repeats.
    pub tools_off: Vec<String>,
}

const MAX_TOOLS_OFF: usize = 256;
const MAX_NAME: usize = 128;
const MAX_CLIENT_ID: usize = 256;

impl Payload {
    fn check(&self) -> Result<(), String> {
        check_server_id(&self.entry).map_err(|e| e.to_string())?;
        lower_hex::<64>(&self.catalogue_sig, "catalogue_sig")?;
        if let Some(id) = &self.client_id
            && (id.is_empty() || id.len() > MAX_CLIENT_ID || id.chars().any(char::is_control))
        {
            return Err(format!(
                "client_id is 1 to {MAX_CLIENT_ID} characters of one line"
            ));
        }
        if self.tools_off.len() > MAX_TOOLS_OFF {
            return Err(format!("tools_off has more than {MAX_TOOLS_OFF} names"));
        }
        for t in &self.tools_off {
            if t.is_empty() || t.len() > MAX_NAME || t.chars().any(char::is_control) {
                return Err(format!(
                    "a tool name is 1 to {MAX_NAME} characters of one line"
                ));
            }
        }
        if !self.tools_off.windows(2).all(|w| w[0] < w[1]) {
            return Err("tools_off isn't sorted without repeats".into());
        }
        Ok(())
    }
}

/// The signed fields of one message, as a desktop writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerBody {
    pub node: DeviceId,
    pub signer: DeviceId,
    pub signed_at: i64,
    pub nonce: [u8; 16],
    /// The nonce of the last server message the Node applied for this server, as it showed.
    pub replaces: Option<[u8; 16]>,
    /// The catalogue file and its signature, as shipped.
    pub catalogue: String,
    pub catalogue_sig: String,
    pub entry: String,
    pub client_id: Option<String>,
    pub tools_off: Vec<String>,
}

impl ServerBody {
    pub fn to_json(&self) -> Value {
        let mut m = envelope(
            self.node,
            self.signer,
            self.signed_at,
            self.nonce,
            self.replaces,
        );
        let mut tools_off = self.tools_off.clone();
        tools_off.sort();
        tools_off.dedup();
        for (k, v) in [
            ("catalogue", json!(self.catalogue)),
            ("catalogue_sig", json!(self.catalogue_sig)),
            ("entry", json!(self.entry)),
            ("client_id", json!(self.client_id)),
            ("tools_off", json!(tools_off)),
        ] {
            m.insert(k.into(), v);
        }
        Value::Object(m)
    }

    /// The message and its signature by `keys`: what the desktop sends.
    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        signed::sign::<ConnectServer>(keys, &self.to_json())
    }
}

/// What the Node needs besides its device list.
#[derive(Clone, Copy)]
pub struct VerifyCtx<'a> {
    pub envelope: Ctx<'a>,
    /// The catalogue key this Node trusts, pinned in its build.
    pub catalogue_key: &'a [u8; 32],
    /// The serial of the catalogue the Node last applied (0 when none).
    pub last_serial: u64,
}

/// A message that passed every check: what the Node applies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub envelope: Envelope,
    /// The catalogue's serial.
    pub serial: u64,
    /// The entry, from the catalogue the Node checked itself.
    pub entry: Entry,
    pub client_id: Option<String>,
    pub tools_off: Vec<String>,
}

/// The envelope's checks, then the catalogue's: its signature with the pinned key, its form,
/// a serial not below the last applied, the entry in it, reviewed, with a data rule the Node
/// knows. Phase 1 takes only an entry that signs in without the person's own app and holds
/// no data rule.
pub fn verify(message: &[u8], signature: &[u8], ctx: &VerifyCtx<'_>) -> Result<Verified, Refusal> {
    let (envelope, p) = signed::verify::<ConnectServer>(message, signature, &ctx.envelope)?;
    from_payload(envelope, p, ctx.catalogue_key, ctx.last_serial)
}

/// A stored message checked again, as the Node does each time it uses the server (a sign-in,
/// a call): the signer is still a member and its signature holds, and the catalogue, the
/// entry and the person's choices are those the message carries, checked against the pinned
/// key. No clock and no nonce: the message was fresh when it was applied, and its serial
/// can't be older than itself. Nothing the Node copied into a column is read.
pub fn reverify(
    message: &[u8],
    signature: &[u8],
    envelope: &Ctx<'_>,
    catalogue_key: &[u8; 32],
) -> Result<Verified, Refusal> {
    let opened = signed::open_envelope::<ConnectServer>(message)?;
    signed::check_signer::<ConnectServer>(&opened.envelope, message, signature, envelope)?;
    let (envelope, p) = opened.payload::<ConnectServer>()?;
    from_payload(envelope, p, catalogue_key, 0)
}

/// The entry of a stored message, taken only from the catalogue it carries, checked against
/// the pinned key. For finding where a server's tokens must be revoked when the server is
/// removed: no signer check, because a removal must work after the desktop that added the
/// server has left. Never use it to run a server.
pub fn stored_entry(message: &[u8], catalogue_key: &[u8; 32]) -> Result<Entry, Refusal> {
    let opened = signed::open_envelope::<ConnectServer>(message)?;
    let (envelope, p) = opened.payload::<ConnectServer>()?;
    Ok(from_payload(envelope, p, catalogue_key, 0)?.entry)
}

fn from_payload(
    envelope: Envelope,
    p: Payload,
    catalogue_key: &[u8; 32],
    last_serial: u64,
) -> Result<Verified, Refusal> {
    catalogue::verify(p.catalogue.as_bytes(), &p.catalogue_sig, catalogue_key)
        .map_err(|_| Refusal::CatalogueSignature)?;
    let cat =
        catalogue::parse(p.catalogue.as_bytes()).map_err(|e| Refusal::Catalogue(e.to_string()))?;
    if cat.serial < last_serial {
        return Err(Refusal::OldCatalogue {
            serial: cat.serial,
            last: last_serial,
        });
    }
    let entry = cat
        .entries
        .into_iter()
        .find(|e| e.id == p.entry)
        .ok_or_else(|| Refusal::UnknownEntry(p.entry.clone()))?;
    if !entry.reviewed() {
        return Err(Refusal::NotReviewed(entry.id));
    }
    // `parse` already refused a rule `rule_named` doesn't know.
    if entry.data_rules.is_some() {
        return Err(Refusal::Unsupported(format!(
            "{}, whose content has data rules",
            entry.service
        )));
    }
    if entry.sign_in != SignIn::Oauth {
        return Err(Refusal::Unsupported(format!(
            "{}, which signs in with your own app",
            entry.service
        )));
    }
    if p.client_id.is_some() {
        return Err(Refusal::Invalid(
            "a client id was given for an entry that registers itself".into(),
        ));
    }
    Ok(Verified {
        envelope,
        serial: cat.serial,
        entry,
        client_id: p.client_id,
        tools_off: p.tools_off,
    })
}

/// A catalogue signature as the message carries it, from the raw 64 bytes.
pub fn sig_hex(sig: &[u8; 64]) -> String {
    hex(sig)
}
