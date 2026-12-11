//! The signed messages a paired device sends a Node (ADR-0014 §6a): the envelope every
//! message kind shares, its nonce table, and the transaction that applies one.
//!
//! The envelope is `<label> v1`, a newline and one JSON object in canonical form, signed with
//! the device's Ed25519 key. The object holds the envelope's fields (`node`, `signer`,
//! `signed_at`, `nonce`, `replaces`) beside the message kind's own. A message kind plugs in
//! with a [`Kind`]: its label, its size cap, the device kinds that may sign it, and a parser
//! for its own fields. The sending device (the desktop) calls [`sign`]; the Node calls
//! [`verify`], which runs the generic steps (1 to 4 of "What the Node checks") against the
//! device list in `sync_devices`, and the kind's own checks follow.
//!
//! Applying a verified message goes through [`apply`], with [`signer_holds`] as its
//! membership check inside the transaction. A nonce is keyed by (`signer`, `nonce`) whatever
//! the message's label, so one can't be used under two labels, and the caps count every kind
//! together. [`apply`] only records nonces and runs the caller's writes in the same
//! transaction; it doesn't check the message itself.

use crate::devices::{DeviceKind, DeviceList};
use crate::identity::{DeviceId, DeviceKeys};
use dn_plugin_api::canonical_json;
use rusqlite::{Connection, TransactionBehavior, params};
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
    /// The Node's database, for the signer in the device list (`sync_devices`).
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
/// sending device's half; a Node only verifies.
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
    let opened = open_envelope::<K>(message)?;
    check_signer::<K>(&opened.envelope, message, signature, ctx)?;
    if (i128::from(opened.envelope.signed_at) - i128::from(ctx.now_ms)).abs()
        > i128::from(WINDOW_MS)
    {
        return Err(Refusal::Clock {
            signed_at: opened.envelope.signed_at,
            now_ms: ctx.now_ms,
        });
    }
    opened.payload::<K>()
}

/// A message whose envelope is read and whose payload is not parsed yet: the signature is
/// checked before `K`'s own fields are looked at.
pub struct Opened {
    pub envelope: Envelope,
    fields: serde_json::Map<String, serde_json::Value>,
}

impl Opened {
    /// `K`'s own fields, parsed. Call it after [`check_signer`].
    pub fn payload<K: Kind>(self) -> Result<(Envelope, K::Payload), Refusal> {
        let payload =
            K::parse(serde_json::Value::Object(self.fields)).map_err(Refusal::Malformed)?;
        Ok((self.envelope, payload))
    }
}

/// Step 1: the size cap, the label, one JSON object that canonical JSON writes again as the
/// same bytes (no whitespace, keys in order, no key twice, integers only and none beyond
/// 2^53 − 1), and the envelope's fields. `K`'s own fields are parsed later, by
/// [`Opened::payload`], once the signature holds.
pub fn open_envelope<K: Kind>(message: &[u8]) -> Result<Opened, Refusal> {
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
    Ok(Opened { envelope, fields })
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

/// Step 3's membership again, for [`apply`]'s `still_valid`, through the open transaction
/// it's handed: `signer` is still a member of a kind in `K::SIGNERS`, and joined no later
/// than `signed_at`. An error is a device list that can't be read.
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

pub(crate) const MIGRATION: &str = "
-- The nonces of signed messages applied in the last 20 minutes (ADR-0014 §6a), every
-- message kind in one table: a pair (signer, nonce) is used once, whatever the label.
CREATE TABLE sync_signed_nonces (
    signer      TEXT    NOT NULL,
    nonce       BLOB    NOT NULL,
    recorded_at INTEGER NOT NULL,
    expires_at  INTEGER NOT NULL,
    PRIMARY KEY (signer, nonce)
);
CREATE INDEX sync_signed_nonces_signer_expiry ON sync_signed_nonces (signer, expires_at);
CREATE INDEX sync_signed_nonces_expiry ON sync_signed_nonces (expires_at);
";

/// How long a nonce is kept after it's recorded: two 10-minute windows.
pub const NONCE_KEPT_MS: i64 = 20 * 60 * 1000;
/// Live nonces one signer may hold, all message kinds together.
pub const NONCES_PER_SIGNER: i64 = 128;
/// Live nonces in all.
pub const NONCES_TOTAL: i64 = 4096;

/// What [`apply`] needs from a verified message's envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nonce<'a> {
    /// The signer's device id, lowercase hex.
    pub signer: &'a str,
    pub nonce: [u8; 16],
    /// The last applied nonce the signer was shown, or `None` when it was shown none.
    pub replaces: Option<[u8; 16]>,
}

/// Why a message wasn't applied. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyRefusal {
    /// The signer isn't a device id in its one canonical form (32 lowercase hex digits).
    Malformed,
    /// The caller's membership check failed inside the transaction.
    NotAMember,
    /// `replaces` isn't the caller's last applied nonce.
    Superseded,
    /// The pair (signer, nonce) was recorded already, under any label.
    Replayed,
    /// The signer, or the Node, holds as many live nonces as it may; room frees up at
    /// `room_at_ms` (Unix milliseconds, the Node's clock).
    TooMany { room_at_ms: i64 },
    /// The database failed.
    Storage(String),
}

impl ApplyRefusal {
    /// The refusal code on the paired channel; `None` for a database failure, which has none.
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Malformed => Some("malformed"),
            Self::NotAMember => Some("not_a_member"),
            Self::Superseded => Some("superseded"),
            Self::Replayed => Some("replayed"),
            Self::TooMany { .. } => Some("too_many"),
            Self::Storage(_) => None,
        }
    }
}

impl std::fmt::Display for ApplyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed => f.write_str("the signer isn't a device id in its canonical form"),
            Self::NotAMember => f.write_str("the device that signed it isn't a member any more"),
            Self::Superseded => f.write_str("another device changed this meanwhile"),
            Self::Replayed => f.write_str("this message was applied already"),
            Self::TooMany { room_at_ms } => write!(
                f,
                "too many signed messages were applied in the last 20 minutes; room frees up \
                 at {room_at_ms} (Unix ms)"
            ),
            Self::Storage(e) => write!(f, "the Node's database failed: {e}"),
        }
    }
}

impl std::error::Error for ApplyRefusal {}

impl From<rusqlite::Error> for ApplyRefusal {
    fn from(e: rusqlite::Error) -> Self {
        Self::Storage(e.to_string())
    }
}

/// Deletes nonces whose `expires_at` has passed (strictly: at `expires_at` itself a message
/// is still inside its window, so its nonce stays). The Node runs it at start; [`apply`] runs it before
/// each insert.
pub fn prune_nonces(conn: &Connection, now_ms: i64) -> rusqlite::Result<usize> {
    conn.execute(
        "DELETE FROM sync_signed_nonces WHERE expires_at < ?1",
        [now_ms],
    )
}

/// Applies a verified message in one `BEGIN IMMEDIATE` transaction, in this order:
/// - the signer must be in its canonical form ([`ApplyRefusal::Malformed`]);
/// - `still_valid` (the caller checks membership and the pairing floor again, on the open
///   transaction it's handed, e.g. with [`signer_holds`]; it must not lock the connection
///   again) refuses with [`ApplyRefusal::NotAMember`];
/// - `replaces` must equal what `last_nonce` reads (the caller's own record of the last
///   applied nonce, `None` if there's none) ([`ApplyRefusal::Superseded`]);
/// - expired nonces are pruned; the pair (signer, nonce) mustn't be recorded under any label
///   ([`ApplyRefusal::Replayed`]); the signer and the Node must have room
///   ([`ApplyRefusal::TooMany`], a live nonce is never evicted).
///
/// Then it records the nonce for [`NONCE_KEPT_MS`], runs `write` and commits. All of it, or
/// none: an error from `write` rolls back the nonce too.
///
/// `in_force` puts the message's effect on the caller's live state (what it holds in memory
/// beside the database). It runs once the commit succeeded, never on a refusal or a failed
/// commit, and before `apply` returns: while `conn` is still borrowed, so a caller holding
/// the connection's lock still holds it, and nothing else that takes that lock (a removal,
/// say) can come between the commit and the live state.
pub fn apply<E: From<ApplyRefusal>>(
    conn: &Connection,
    nonce: &Nonce<'_>,
    now_ms: i64,
    still_valid: impl FnOnce(&Connection) -> bool,
    last_nonce: impl FnOnce(&Connection) -> rusqlite::Result<Option<[u8; 16]>>,
    write: impl FnOnce(&Connection) -> Result<(), E>,
    in_force: impl FnOnce(),
) -> Result<(), E> {
    let r = |e: rusqlite::Error| E::from(ApplyRefusal::from(e));
    let tx =
        rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(r)?;
    // The signer is how a removed device's rows are found and how the per-signer cap counts:
    // only its one canonical form, so neither can be dodged by writing it another way.
    if nonce.signer.len() != 32
        || !nonce
            .signer
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(ApplyRefusal::Malformed.into());
    }
    if !still_valid(&tx) {
        return Err(ApplyRefusal::NotAMember.into());
    }
    if last_nonce(&tx).map_err(r)? != nonce.replaces {
        return Err(ApplyRefusal::Superseded.into());
    }
    prune_nonces(&tx, now_ms).map_err(r)?;
    let recorded: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sync_signed_nonces WHERE signer = ?1 AND nonce = ?2)",
            params![nonce.signer, nonce.nonce.as_slice()],
            |r| r.get(0),
        )
        .map_err(r)?;
    if recorded {
        return Err(ApplyRefusal::Replayed.into());
    }
    // Each cap with the time its first live nonce expires.
    let live = |sql: &str, p: &[&dyn rusqlite::ToSql]| {
        tx.query_row(sql, p, |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
        })
    };
    let signer_live = live(
        "SELECT COUNT(*), MIN(expires_at) FROM sync_signed_nonces WHERE signer = ?1",
        &[&nonce.signer],
    )
    .map_err(r)?;
    let all_live = live(
        "SELECT COUNT(*), MIN(expires_at) FROM sync_signed_nonces",
        &[],
    )
    .map_err(r)?;
    for ((count, first_expiry), cap) in [(signer_live, NONCES_PER_SIGNER), (all_live, NONCES_TOTAL)]
    {
        if count >= cap {
            return Err(ApplyRefusal::TooMany {
                // The nonces go once `now` is past their expiry.
                room_at_ms: first_expiry.map_or(now_ms, |t| t + 1),
            }
            .into());
        }
    }
    tx.execute(
        "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
         VALUES (?1, ?2, ?3, ?4)",
        params![
            nonce.signer,
            nonce.nonce.as_slice(),
            now_ms,
            now_ms + NONCE_KEPT_MS
        ],
    )
    .map_err(r)?;
    write(&tx)?;
    tx.commit().map_err(r)?;
    in_force();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        dn_store::open_in_memory(&[dn_store::MigrationSet::new("sync", crate::migrations())])
            .unwrap()
    }

    /// A short name stands for a device id: repeated to its 32 hex digits.
    fn device(name: &str) -> String {
        name.repeat(32 / name.len())
    }

    fn nonces(c: &Connection) -> i64 {
        c.query_row("SELECT COUNT(*) FROM sync_signed_nonces", [], |r| r.get(0))
            .unwrap()
    }

    /// Applies `nonce` with a caller table `t` holding the last nonce, as a message kind
    /// would: `write` stores the new last nonce.
    fn put(
        c: &Connection,
        signer: &str,
        n: u128,
        replaces: Option<u128>,
        now: i64,
    ) -> Result<(), ApplyRefusal> {
        let signer = device(signer);
        let nonce = Nonce {
            signer: &signer,
            nonce: n.to_be_bytes(),
            replaces: replaces.map(u128::to_be_bytes),
        };
        apply(
            c,
            &nonce,
            now,
            |_| true,
            |tx| {
                use rusqlite::OptionalExtension;
                tx.query_row("SELECT nonce FROM t", [], |r| r.get::<_, Vec<u8>>(0))
                    .optional()
                    .map(|v| v.map(|v| v.try_into().unwrap()))
            },
            |tx| {
                tx.execute("DELETE FROM t", [])?;
                tx.execute(
                    "INSERT INTO t (nonce) VALUES (?1)",
                    [n.to_be_bytes().as_slice()],
                )?;
                Ok(())
            },
            || {},
        )
    }

    fn with_table() -> Connection {
        let c = db();
        c.execute_batch("CREATE TABLE t (nonce BLOB NOT NULL)")
            .unwrap();
        c
    }

    fn fill(c: &Connection, signer: &str, count: i64, base: u128, expires_from: i64) {
        for i in 0..count {
            c.execute(
                "INSERT INTO sync_signed_nonces (signer, nonce, recorded_at, expires_at)
                 VALUES (?1, ?2, 0, ?3)",
                params![
                    signer,
                    (base + i as u128).to_be_bytes().as_slice(),
                    expires_from + i
                ],
            )
            .unwrap();
        }
    }

    #[test]
    fn a_nonce_applies_once_and_replaces_must_name_the_last() {
        let c = with_table();
        put(&c, "aa", 1, None, 10).unwrap();
        assert_eq!(put(&c, "aa", 2, None, 11), Err(ApplyRefusal::Superseded));
        assert_eq!(put(&c, "aa", 1, Some(1), 11), Err(ApplyRefusal::Replayed));
        // Another signer may draw the same bytes.
        put(&c, "bb", 1, Some(1), 11).unwrap();
        assert_eq!(nonces(&c), 2);
        assert_eq!(
            put(&c, "AA", 3, Some(1), 12),
            Err(ApplyRefusal::Malformed),
            "only the canonical signer"
        );
    }

    #[test]
    fn a_failing_membership_check_or_write_leaves_nothing() {
        let c = with_table();
        let signer = device("aa");
        let n = Nonce {
            signer: &signer,
            nonce: [1; 16],
            replaces: None,
        };
        let none = |_: &Connection| Ok(None);
        let never = || panic!("in_force ran without a commit");
        let e = apply::<ApplyRefusal>(&c, &n, 10, |_| false, none, |_| Ok(()), never).unwrap_err();
        assert_eq!(e.code(), Some("not_a_member"));
        let e = apply(
            &c,
            &n,
            10,
            |_| true,
            none,
            |_| Err(ApplyRefusal::Storage("the caller's write failed".into())),
            never,
        )
        .unwrap_err();
        assert_eq!(e.code(), None);
        assert_eq!(nonces(&c), 0, "the write's failure rolled the nonce back");
        // `in_force` runs once, after the commit: the nonce is there for it to see.
        let mut seen = None;
        apply::<ApplyRefusal>(
            &c,
            &n,
            10,
            |_| true,
            none,
            |_| Ok(()),
            || {
                seen = Some(nonces(&c));
            },
        )
        .unwrap();
        assert_eq!(seen, Some(1), "in_force saw the committed nonce");
        // A refusal after a commit (the replay) doesn't run it.
        let e = apply::<ApplyRefusal>(&c, &n, 11, |_| true, none, |_| Ok(()), never).unwrap_err();
        assert_eq!(e, ApplyRefusal::Replayed);
    }

    /// `still_valid` is handed the open transaction: it sees the transaction's own writes
    /// (here a row inserted by a check that then holds), and what it reads is the state the
    /// writes commit against.
    #[test]
    fn still_valid_runs_on_the_open_transaction() {
        let c = with_table();
        let signer = device("aa");
        let n = Nonce {
            signer: &signer,
            nonce: [1; 16],
            replaces: None,
        };
        let e = apply::<ApplyRefusal>(
            &c,
            &n,
            10,
            |tx| {
                assert!(!tx.is_autocommit(), "inside the transaction");
                tx.execute("INSERT INTO t (nonce) VALUES (x'00')", [])
                    .unwrap();
                false
            },
            |_| Ok(None),
            |_| Ok(()),
            || panic!("refused"),
        )
        .unwrap_err();
        assert_eq!(e, ApplyRefusal::NotAMember);
        let rows: i64 = c
            .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 0, "its write rolled back with the refusal");
    }

    /// The caps: 128 per signer and 4,096 in all, refused with when room frees up, and no
    /// live nonce is evicted.
    #[test]
    fn at_a_cap_a_nonce_is_refused_and_none_is_evicted() {
        let c = with_table();
        let now = 1_000;
        fill(&c, &device("aa"), NONCES_PER_SIGNER, 1_000_000, now + 500);
        assert_eq!(
            put(&c, "aa", 1, None, now),
            Err(ApplyRefusal::TooMany {
                room_at_ms: now + 501
            })
        );
        assert_eq!(nonces(&c), NONCES_PER_SIGNER);
        put(&c, "bb", 1, None, now).unwrap();
        let mut filled = NONCES_PER_SIGNER + 1;
        let mut s = 0;
        while filled < NONCES_TOTAL {
            let n = (NONCES_TOTAL - filled).min(NONCES_PER_SIGNER - 1);
            fill(
                &c,
                &format!("s{s}"),
                n,
                2_000_000 + filled as u128,
                now + 100,
            );
            filled += n;
            s += 1;
        }
        let e = put(&c, "cc", 2, Some(1), now).unwrap_err();
        assert_eq!(
            (e.code(), e),
            (
                Some("too_many"),
                ApplyRefusal::TooMany {
                    room_at_ms: now + 101
                }
            )
        );
        assert_eq!(nonces(&c), NONCES_TOTAL);
        // Once the oldest expire, there's room again: they're pruned before the insert.
        put(&c, "cc", 2, Some(1), now + 101).unwrap();
        assert!(prune_nonces(&c, now + 10_000).unwrap() > 0);
        assert_eq!(nonces(&c), 2, "bb's and cc's are kept for 20 minutes");
        assert_eq!(prune_nonces(&c, now + 102 + NONCE_KEPT_MS).unwrap(), 2);
    }

    /// A nonce is kept through the last moment a message it covers can still be accepted:
    /// signed at most `WINDOW_MS` ahead, then valid until `WINDOW_MS` after that, which is
    /// `NONCE_KEPT_MS` after it was recorded. At exactly that moment it is still there.
    #[test]
    fn a_nonce_lives_through_the_last_moment_its_message_can_be_accepted() {
        assert_eq!(NONCE_KEPT_MS, 2 * WINDOW_MS);
        let c = with_table();
        let now = 1_000_000;
        put(&c, "aa", 1, None, now).unwrap();
        assert_eq!(prune_nonces(&c, now + NONCE_KEPT_MS).unwrap(), 0);
        assert_eq!(
            put(&c, "aa", 1, Some(1), now + NONCE_KEPT_MS),
            Err(ApplyRefusal::Replayed)
        );
        assert_eq!(prune_nonces(&c, now + NONCE_KEPT_MS + 1).unwrap(), 1);
    }
}

/// The envelope with a message kind for these tests only, `dn-test-ping`. The tests of a
/// real kind beside it (a nonce shared across labels, the caps across kinds) are the app's,
/// where the add-on consent is.
#[cfg(test)]
mod kind_tests {
    use super::*;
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

    /// Another test kind, for a label that isn't Ping's: only a desktop signs it.
    struct Pong;

    impl Kind for Pong {
        const LABEL: &'static str = "dn-test-pong";
        const MAX_MESSAGE: usize = 1024;
        const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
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
            let conn = dn_store::open_in_memory(&[dn_store::MigrationSet::new(
                "sync",
                crate::migrations(),
            )])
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
            apply::<ApplyRefusal>(
                &self.conn,
                &Nonce {
                    signer: &signer,
                    nonce: env.nonce,
                    replaces: env.replaces,
                },
                NOW,
                |tx| signer_holds::<Ping>(tx, env.signer, env.signed_at).unwrap(),
                |_| Ok(None),
                |_| Ok(()),
                || {},
            )
            .map_err(|e| e.code().unwrap_or("storage").to_string())?;
            Ok(payload)
        }
    }

    fn hex(n: u128) -> String {
        n.to_be_bytes().iter().map(|b| format!("{b:02x}")).collect()
    }

    /// A kind goes through the whole generic path: signed, verified with its own label and
    /// signers, applied once, its replay refused.
    #[test]
    fn a_kind_goes_through_the_generic_path() {
        let w = World::new();
        let body = w.ping(&w.phone, 1, "hello");
        assert_eq!(
            w.apply_ping(&w.phone, &body),
            Ok(PingPayload {
                text: "hello".into()
            })
        );
        assert_eq!(w.apply_ping(&w.phone, &body), Err("replayed".into()));
        // A Node may not sign it; another kind's label isn't this one's.
        let (m, s) = sign::<Ping>(&w.node, &w.ping(&w.node, 2, "x")).unwrap();
        assert_eq!(
            verify::<Ping>(&m, &s, &w.ctx()),
            Err(Refusal::SignerKind(DeviceKind::Node))
        );
        let (m, s) = sign::<Pong>(&w.laptop, &w.ping(&w.laptop, 3, "x")).unwrap();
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
        // The signature comes before the payload is read: a bad one is `bad_signature` even
        // when the payload is malformed too.
        let mut b = w.ping(&w.laptop, 7, "x");
        b["extra"] = json!(1);
        let (m, mut s) = sign::<Ping>(&w.laptop, &b).unwrap();
        s[0] ^= 1;
        assert_eq!(verify::<Ping>(&m, &s, &w.ctx()), Err(Refusal::BadSignature));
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
        assert_eq!(signer_holds::<Pong>(&w.conn, w.laptop.id(), NOW), Ok(true));
        assert_eq!(
            signer_holds::<Pong>(&w.conn, w.phone.id(), NOW),
            Ok(false),
            "removed"
        );
        assert_eq!(
            signer_holds::<Ping>(&w.conn, w.node.id(), NOW),
            Ok(false),
            "a Node may not sign a ping"
        );
    }
}
