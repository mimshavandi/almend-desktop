//! The envelope every signed message from a paired device to the Node shares (ADR-0014
//! §6a): `<label> v1`, a newline and one JSON object in canonical form, signed with the
//! device's Ed25519 key. The object holds the envelope's fields (`node`, `signer`,
//! `signed_at`, `nonce`, `replaces`) beside the message kind's own.
//!
//! A message kind plugs in with a [`Kind`]: its label, its size cap, the device kinds that
//! may sign it, and a parser for its own fields. [`verify`] runs the generic steps (1 to 4
//! of "What the Node checks"); the kind's own checks follow. Applying it goes through
//! [`dn_sync::signed::apply`], with [`signer_holds`] as its membership check inside the
//! transaction, and records the nonce in the table every kind shares.

use dn_plugin_api::canonical_json;
use dn_store::Connection;
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::identity::{DeviceId, DeviceKeys};
use serde::{Deserialize, Deserializer};

/// How far `signed_at` may be from the Node's clock, either way.
pub const WINDOW_MS: i64 = 10 * 60 * 1000;

/// One kind of signed message.
pub trait Kind {
    /// The label without its version: the signed bytes start with `<LABEL> v1` and a newline.
    const LABEL: &'static str;
    /// The most the signed bytes may be; more is refused before anything is parsed.
    const MAX_MESSAGE: usize;
    /// The device kinds that may sign it.
    const SIGNERS: &'static [DeviceKind];
    /// The kind's own fields, read.
    type Payload;
    /// Reads the object's fields other than the envelope's, already in canonical form. Any
    /// field it doesn't know must be refused. An error is `malformed`, with this sentence.
    fn parse(fields: serde_json::Value) -> Result<Self::Payload, String>;
}

/// The envelope's fields, read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Envelope {
    /// The Node the message is for.
    pub node: DeviceId,
    pub signer: DeviceId,
    /// Unix milliseconds, on the signer's clock.
    pub signed_at: i64,
    pub nonce: [u8; 16],
    /// The last applied nonce the signer was shown, or `None` when it was shown none.
    pub replaces: Option<[u8; 16]>,
}

/// What a check needs from the Node.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    /// This Node's device id.
    pub node: DeviceId,
    /// The Node's database, for the signer in dn-sync's device list.
    pub devices: &'a Connection,
    /// The Node's clock, Unix milliseconds.
    pub now_ms: i64,
}

/// Why the envelope was refused. A message kind maps these to its own refusals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Step 1: not the one canonical form; says what's wrong.
    Malformed(String),
    /// Step 2: it names another Node.
    WrongNode,
    /// Step 3: the signer isn't in the device list, or was removed.
    NotAMember,
    /// Step 3: the signer is a member of a kind that may not sign this message.
    SignerKind(DeviceKind),
    /// Step 3: the signature doesn't check under strict Ed25519.
    BadSignature,
    /// Step 3: signed before the signer joined the group.
    BeforePairing { signed_at: i64, added_at: i64 },
    /// Step 4: more than ten minutes from the Node's clock.
    Clock { signed_at: i64, now_ms: i64 },
    /// The device list couldn't be read (retryable; the cause is for the log only).
    Unavailable(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(why) => write!(f, "the message isn't in its one signed form: {why}"),
            Self::WrongNode => f.write_str("the message was signed for another Node"),
            Self::NotAMember => {
                f.write_str("the device that signed it isn't a member of the group")
            }
            Self::SignerKind(kind) => write!(f, "a device of kind {kind:?} can't sign it"),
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
            Self::Unavailable(e) => write!(f, "the Node's device list can't be read: {e}"),
        }
    }
}

impl std::error::Error for Refusal {}

/// `body` (envelope and payload fields) as `K`'s signed bytes, and its signature by `keys`.
/// Fails if `body` has no canonical form (a fraction, an integer beyond 2^53 − 1). The
/// sending device's half: on a Node only tests sign.
#[cfg_attr(not(test), allow(dead_code))]
pub fn sign<K: Kind>(
    keys: &DeviceKeys,
    body: &serde_json::Value,
) -> Result<(Vec<u8>, [u8; 64]), String> {
    let mut message = prefix::<K>().into_bytes();
    message.extend(canonical_json(body).map_err(|e| e.message)?);
    let signature = keys.sign(&message);
    Ok((message, signature))
}

/// Steps 1 to 4, in order: the first that fails is the refusal.
pub fn verify<K: Kind>(
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(Envelope, K::Payload), Refusal> {
    let (envelope, payload) = open::<K>(message)?;
    check_signer::<K>(&envelope, message, signature, ctx)?;
    if (i128::from(envelope.signed_at) - i128::from(ctx.now_ms)).abs() > i128::from(WINDOW_MS) {
        return Err(Refusal::Clock {
            signed_at: envelope.signed_at,
            now_ms: ctx.now_ms,
        });
    }
    Ok((envelope, payload))
}

/// Step 1: the size cap, the label, one JSON object that canonical JSON writes again as the
/// same bytes (no whitespace, keys in order, no key twice, integers only and none beyond
/// 2^53 − 1), the envelope's fields, and `K`'s own.
pub fn open<K: Kind>(message: &[u8]) -> Result<(Envelope, K::Payload), Refusal> {
    let bad = Refusal::Malformed;
    if message.len() > K::MAX_MESSAGE {
        return Err(bad(format!(
            "it's {} bytes; the most is {}",
            message.len(),
            K::MAX_MESSAGE
        )));
    }
    let body = message
        .strip_prefix(prefix::<K>().as_bytes())
        .ok_or_else(|| {
            bad(format!(
                "it doesn't start with `{} v1` and a newline",
                K::LABEL
            ))
        })?;
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| bad(format!("it isn't one JSON value: {e}")))?;
    let serde_json::Value::Object(mut fields) = value else {
        return Err(bad("it isn't a JSON object".into()));
    };
    let again =
        canonical_json(&serde_json::Value::Object(fields.clone())).map_err(|e| bad(e.message))?;
    if again != body {
        return Err(bad("it isn't in canonical JSON".into()));
    }
    let mut own = serde_json::Map::new();
    for key in ["node", "signer", "signed_at", "nonce", "replaces"] {
        if let Some(v) = fields.remove(key) {
            own.insert(key.into(), v);
        }
    }
    let w: EnvelopeWire =
        serde_json::from_value(serde_json::Value::Object(own)).map_err(|e| bad(e.to_string()))?;
    let payload = K::parse(serde_json::Value::Object(fields)).map_err(bad)?;
    let envelope = Envelope {
        node: DeviceId(lower_hex(&w.node, "node").map_err(bad)?),
        signer: DeviceId(lower_hex(&w.signer, "signer").map_err(bad)?),
        signed_at: w.signed_at,
        nonce: lower_hex(&w.nonce, "nonce").map_err(bad)?,
        replaces: w
            .replaces
            .as_deref()
            .map(|r| lower_hex(r, "replaces"))
            .transpose()
            .map_err(bad)?,
    };
    Ok((envelope, payload))
}

/// Steps 2 and 3: `node` is this Node; the signer a current member of a kind in
/// `K::SIGNERS`; the signature strict under its key; `signed_at` not before it joined.
pub fn check_signer<K: Kind>(
    envelope: &Envelope,
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(), Refusal> {
    if envelope.node != ctx.node {
        return Err(Refusal::WrongNode);
    }
    let device = DeviceList::get(ctx.devices, envelope.signer)
        .map_err(|e| Refusal::Unavailable(e.to_string()))?
        .filter(|d| d.is_member())
        .ok_or(Refusal::NotAMember)?;
    if !K::SIGNERS.contains(&device.kind) {
        return Err(Refusal::SignerKind(device.kind));
    }
    device
        .keys
        .verify_strict(message, signature)
        .map_err(|_| Refusal::BadSignature)?;
    if envelope.signed_at < device.added_at {
        return Err(Refusal::BeforePairing {
            signed_at: envelope.signed_at,
            added_at: device.added_at,
        });
    }
    Ok(())
}

/// Step 3's membership again, for [`dn_sync::signed::apply`]'s `still_valid`, through the
/// transaction's own connection: `signer` is still a member of a kind in `K::SIGNERS`, and
/// joined no later than `signed_at`. An error is a device list that can't be read.
pub fn signer_holds<K: Kind>(
    conn: &Connection,
    signer: DeviceId,
    signed_at: i64,
) -> Result<bool, String> {
    Ok(DeviceList::get(conn, signer)
        .map_err(|e| e.to_string())?
        .is_some_and(|d| d.is_member() && K::SIGNERS.contains(&d.kind) && d.added_at <= signed_at))
}

/// Exactly `N` bytes as `2N` lowercase hex digits; the error says `what` isn't.
pub fn lower_hex<const N: usize>(text: &str, what: &str) -> Result<[u8; N], String> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let refused = || format!("{what} isn't {} lowercase hex digits", N * 2);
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

fn prefix<K: Kind>() -> String {
    format!("{} v1\n", K::LABEL)
}

/// The envelope's fields as they're written: exactly these, none missing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeWire {
    node: String,
    signer: String,
    signed_at: i64,
    nonce: String,
    /// Present, and `null` or a nonce.
    #[serde(deserialize_with = "present")]
    replaces: Option<String>,
}

/// With `deserialize_with`, serde doesn't take a missing field as `None`: `replaces` must be
/// written, as `null` when the signer was shown no nonce.
fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::consent;
    use dn_store::MigrationSet;
    use dn_sync::signed::{ApplyRefusal, NONCES_PER_SIGNER, Nonce};
    use serde_json::{Value, json};

    const NOW: i64 = 1_000_000_000;
    const ADDED: i64 = 1_000;

    /// A message kind for these tests only: a short text, signed by a desktop or a phone.
    struct Ping;

    #[derive(Debug, PartialEq, Eq, Deserialize)]
    #[serde(deny_unknown_fields)]
    struct PingPayload {
        text: String,
    }

    impl Kind for Ping {
        const LABEL: &'static str = "dn-test-ping";
        const MAX_MESSAGE: usize = 1024;
        const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop, DeviceKind::Phone];
        type Payload = PingPayload;
        fn parse(fields: Value) -> Result<PingPayload, String> {
            serde_json::from_value(fields).map_err(|e| e.to_string())
        }
    }

    struct World {
        conn: Connection,
        node: DeviceKeys,
        laptop: DeviceKeys,
        phone: DeviceKeys,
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
            for (k, name, kind) in [
                (&laptop, "Laptop", DeviceKind::Desktop),
                (&phone, "Phone", DeviceKind::Phone),
            ] {
                DeviceList::add(&conn, &k.public(), name, kind, None, ADDED).unwrap();
            }
            Self {
                conn,
                node,
                laptop,
                phone,
            }
        }

        fn ctx(&self) -> Ctx<'_> {
            Ctx {
                node: self.node.id(),
                devices: &self.conn,
                now_ms: NOW,
            }
        }

        fn ping(&self, signer: &DeviceKeys, nonce: u128, text: &str) -> Value {
            json!({
                "node": self.node.id().to_hex(),
                "signer": signer.id().to_hex(),
                "signed_at": NOW - 1_000,
                "nonce": hex(nonce),
                "replaces": null,
                "text": text,
            })
        }

        /// Verifies a ping and applies it as a kind with no chain would: `replaces` must be
        /// null, and the write is nothing of its own.
        fn apply_ping(&self, keys: &DeviceKeys, body: &Value) -> Result<PingPayload, String> {
            let (m, s) = sign::<Ping>(keys, body).unwrap();
            let (env, payload) = verify::<Ping>(&m, &s, &self.ctx()).map_err(|e| e.to_string())?;
            let signer = env.signer.to_hex();
            dn_sync::signed::apply::<ApplyRefusal>(
                &self.conn,
                &Nonce {
                    signer: &signer,
                    nonce: env.nonce,
                    replaces: env.replaces,
                },
                NOW,
                || signer_holds::<Ping>(&self.conn, env.signer, env.signed_at).unwrap(),
                |_| Ok(None),
                |_| Ok(()),
            )
            .map_err(|e| e.code().unwrap_or("storage").to_string())?;
            Ok(payload)
        }
    }

    fn hex(n: u128) -> String {
        consent::hex(&n.to_be_bytes())
    }

    /// A second kind goes through the whole generic path: signed, verified with its own
    /// label and signers, applied once, its replay refused.
    #[test]
    fn a_second_kind_goes_through_the_generic_path() {
        let w = World::new();
        let body = w.ping(&w.phone, 1, "hello");
        assert_eq!(
            w.apply_ping(&w.phone, &body),
            Ok(PingPayload {
                text: "hello".into()
            })
        );
        assert_eq!(w.apply_ping(&w.phone, &body), Err("replayed".into()));
        // A Node may not sign it; the add-on consent's label isn't this one's.
        let (m, s) = sign::<Ping>(&w.node, &w.ping(&w.node, 2, "x")).unwrap();
        assert_eq!(
            verify::<Ping>(&m, &s, &w.ctx()),
            Err(Refusal::SignerKind(DeviceKind::Node))
        );
        let (m, s) = sign::<consent::AddonConsent>(&w.laptop, &w.ping(&w.laptop, 3, "x")).unwrap();
        assert!(matches!(
            verify::<Ping>(&m, &s, &w.ctx()),
            Err(Refusal::Malformed(why)) if why.contains("dn-test-ping v1")
        ));
        // Its own fields are its parser's: one too many, or one missing, is malformed.
        for edit in [
            Box::new(|b: &mut Value| b["extra"] = json!(1)) as Box<dyn Fn(&mut Value)>,
            Box::new(|b: &mut Value| {
                b.as_object_mut().unwrap().remove("text");
            }),
            Box::new(|b: &mut Value| {
                b.as_object_mut().unwrap().remove("replaces");
            }),
        ] {
            let mut b = w.ping(&w.laptop, 4, "x");
            edit(&mut b);
            let (m, s) = sign::<Ping>(&w.laptop, &b).unwrap();
            assert!(matches!(
                verify::<Ping>(&m, &s, &w.ctx()),
                Err(Refusal::Malformed(_))
            ));
        }
        // The size cap is the kind's own.
        let big = w.ping(&w.laptop, 5, &"x".repeat(Ping::MAX_MESSAGE));
        let (m, s) = sign::<Ping>(&w.laptop, &big).unwrap();
        assert!(matches!(
            verify::<Ping>(&m, &s, &w.ctx()),
            Err(Refusal::Malformed(why)) if why.contains("the most is 1024")
        ));
        // The clock window is the envelope's.
        let mut late = w.ping(&w.laptop, 6, "x");
        late["signed_at"] = json!(NOW + WINDOW_MS + 1);
        let (m, s) = sign::<Ping>(&w.laptop, &late).unwrap();
        assert_eq!(
            verify::<Ping>(&m, &s, &w.ctx()),
            Err(Refusal::Clock {
                signed_at: NOW + WINDOW_MS + 1,
                now_ms: NOW
            })
        );
    }

    /// The nonce table is shared: a nonce the laptop used for an add-on's consent is
    /// `replayed` as a ping, and the other way round.
    #[test]
    fn a_nonce_used_under_one_label_is_replayed_under_another() {
        let w = World::new();
        let twin = consent::tests::twin();
        let mut body = consent::tests::consent_body(w.node.id(), w.laptop.id(), &twin, NOW - 5_000);
        body["nonce"] = json!(hex(7));
        let (m, s) = consent::tests::signed(&w.laptop, &body);
        let ctx = consent::VerifyCtx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
            addons: std::slice::from_ref(&twin),
        };
        let v = consent::verify_consent(&m, &s, &ctx).unwrap();
        dn_addons::consent::apply_consent(&w.conn, &v.consent, NOW, || true).unwrap();
        assert_eq!(
            w.apply_ping(&w.laptop, &w.ping(&w.laptop, 7, "x")),
            Err("replayed".into())
        );
        // The other way: a ping's nonce, then a consent with it.
        w.apply_ping(&w.laptop, &w.ping(&w.laptop, 8, "x")).unwrap();
        body["nonce"] = json!(hex(8));
        body["replaces"] = json!(hex(7));
        let (m, s) = consent::tests::signed(&w.laptop, &body);
        let v = consent::verify_consent(&m, &s, &ctx).unwrap();
        assert_eq!(
            dn_addons::consent::apply_consent(&w.conn, &v.consent, NOW, || true),
            Err(dn_addons::consent::ConsentRefusal::Replayed)
        );
        // Another signer may draw the same bytes under either label.
        w.apply_ping(&w.phone, &w.ping(&w.phone, 7, "x")).unwrap();
    }

    /// The per-signer cap counts every kind together: 127 pings and a consent fill it, and
    /// the next ping is `too_many`.
    #[test]
    fn the_caps_count_every_kind_together() {
        let w = World::new();
        for n in 0..NONCES_PER_SIGNER - 1 {
            w.apply_ping(&w.laptop, &w.ping(&w.laptop, 1_000 + n as u128, "x"))
                .unwrap();
        }
        let twin = consent::tests::twin();
        let body = consent::tests::consent_body(w.node.id(), w.laptop.id(), &twin, NOW - 5_000);
        let (m, s) = consent::tests::signed(&w.laptop, &body);
        let ctx = consent::VerifyCtx {
            node: w.node.id(),
            devices: &w.conn,
            now_ms: NOW,
            addons: std::slice::from_ref(&twin),
        };
        let v = consent::verify_consent(&m, &s, &ctx).unwrap();
        dn_addons::consent::apply_consent(&w.conn, &v.consent, NOW, || true).unwrap();
        assert_eq!(
            w.apply_ping(&w.laptop, &w.ping(&w.laptop, 1, "x")),
            Err("too_many".into())
        );
        // The phone has room of its own.
        w.apply_ping(&w.phone, &w.ping(&w.phone, 1, "x")).unwrap();
    }

    /// The membership check inside the transaction: a signer removed after `verify` is
    /// refused, and so is one whose `added_at` is now after `signed_at`.
    #[test]
    fn the_signer_is_checked_again_inside_the_transaction() {
        let w = World::new();
        let (m, s) = sign::<Ping>(&w.phone, &w.ping(&w.phone, 1, "x")).unwrap();
        let (env, _) = verify::<Ping>(&m, &s, &w.ctx()).unwrap();
        assert_eq!(
            signer_holds::<Ping>(&w.conn, env.signer, env.signed_at),
            Ok(true)
        );
        assert_eq!(
            signer_holds::<Ping>(&w.conn, env.signer, ADDED - 1),
            Ok(false),
            "before it joined"
        );
        DeviceList::remove(&w.conn, w.phone.id(), NOW).unwrap();
        assert_eq!(
            signer_holds::<Ping>(&w.conn, env.signer, env.signed_at),
            Ok(false)
        );
        assert_eq!(
            signer_holds::<consent::AddonConsent>(&w.conn, w.laptop.id(), NOW),
            Ok(true)
        );
        assert_eq!(
            signer_holds::<consent::AddonConsent>(&w.conn, w.node.id(), NOW),
            Ok(false),
            "a Node may not sign a consent"
        );
    }
}
