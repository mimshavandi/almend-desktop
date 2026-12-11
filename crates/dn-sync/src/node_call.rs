//! `dn-node-call v1`: a call from a paired device to its Node, or the Node's answer, as one
//! sealed 64 KiB message for the receiver's call mailbox (ADR-0016 Amendment B, B2 to B4).
//!
//! This module is the wrapper only: building a call ([`build`]), the receiver's steps 1 to 6
//! ([`open`]) and the seen table that step 6 reads and step 8 writes ([`record_seen`]). It
//! does no network I/O and doesn't read the inner message. The inner message keeps its own
//! signature and is handled by its own kind.

use crate::b64;
use crate::devices::DeviceList;
use crate::identity::{DeviceId, DeviceKeys, PublicIdentity};
use crate::seal::{Sealed, open_from, seal_to_device};
use aws_lc_rs::digest::{SHA256, digest};
use dn_plugin_api::canonical_json;
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};

/// The padded size of every call's plaintext (B3).
pub const BUCKET: usize = 65_536;
/// The most a plaintext may be: the bucket less its 4-byte length.
pub const MAX_PLAINTEXT: usize = BUCKET - 4;
/// The size of every sealed call: the bucket, HPKE's 32-byte encapsulated key and 16-byte tag.
pub const SEALED_LEN: usize = BUCKET + 32 + 16;
/// The most the inner message may be (B3).
pub const MAX_INNER: usize = 16 * 1024;
/// How far `at` may be from the receiver's clock, either way (B4 step 5).
pub const WINDOW_MS: i64 = 10 * 60 * 1000;
/// How long an `id` stays in the seen table.
pub const SEEN_KEPT_MS: i64 = 20 * 60 * 1000;
/// Ids kept per sender.
pub const SEEN_PER_SENDER: i64 = 128;
/// Ids kept in all.
pub const SEEN_TOTAL: i64 = 4096;
const INFO: &[u8] = b"dn-node-call v1 seal";
const FIELDS: [&str; 9] = ["at", "dir", "from", "id", "minor", "msg", "re", "to", "v"];

/// Which way a call goes. A Node accepts requests; a device accepts answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Request,
    Answer,
}

impl Direction {
    fn label(self) -> &'static str {
        match self {
            Self::Request => "dn-node-call v1 request",
            Self::Answer => "dn-node-call v1 answer",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::Answer => "answer",
        }
    }
    /// The byte bound into the seal's associated data.
    fn byte(self) -> u8 {
        match self {
            Self::Request => 1,
            Self::Answer => 2,
        }
    }
}

/// Why a call was dropped. The receiver acknowledges and deletes it in every case, and
/// answers nothing to a call that failed [`Drop::NotAMember`] or anything before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drop {
    /// Step 1: not the exact size, doesn't open, or its padding is wrong.
    Unopened,
    /// Step 2: the plaintext isn't `{from, body, sig}` with a `from` in its canonical form.
    Malformed,
    /// Step 3: `from` isn't a current member, or the signature doesn't verify.
    NotAMember,
    /// Step 4: the body isn't canonical, has other fields, or names another sender,
    /// receiver or direction.
    BadBody(&'static str),
    /// Step 5: `at` is more than 10 minutes from the receiver's clock.
    Clock,
    /// Step 6: the `id` was seen already, or the seen table is full.
    Seen,
    /// The device list or seen table couldn't be read.
    Storage(String),
}

/// What the sender keeps of a request, to match its answer (B5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sent {
    pub id: [u8; 16],
    /// SHA-256 of the signed bytes: what an answer's `re` must equal.
    pub hash: [u8; 32],
}

/// A call that passed steps 1 to 6.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    pub from: DeviceId,
    pub id: [u8; 16],
    pub minor: u32,
    pub at: i64,
    /// For an answer: SHA-256 of the request's signed bytes.
    pub re: Option<[u8; 32]>,
    /// The inner message, still to be handled by its own kind.
    pub msg: Vec<u8>,
}

/// Who a call is for.
pub struct To<'a> {
    pub device: &'a PublicIdentity,
    /// The receiver's call mailbox id.
    pub mailbox: [u8; 32],
}

fn signed_bytes(dir: Direction, mailbox: &[u8; 32], body: &[u8]) -> Vec<u8> {
    let mut out = dir.label().as_bytes().to_vec();
    out.push(b'\n');
    out.extend_from_slice(mailbox);
    out.extend_from_slice(body);
    out
}

fn aad(mailbox: &[u8; 32], dir: Direction) -> [u8; 33] {
    let mut a = [0u8; 33];
    a[..32].copy_from_slice(mailbox);
    a[32] = dir.byte();
    a
}

fn hex16(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; N];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[allow(clippy::too_many_arguments)] // one call's fields, each named at the call site
/// A call from `keys` to `to`, sealed and ready for the receiver's call mailbox. `re` is the
/// request's [`Sent::hash`] for an answer and `None` for a request. Fails if the inner
/// message is over 16 KiB.
pub fn build(
    keys: &DeviceKeys,
    dir: Direction,
    to: &To<'_>,
    id: [u8; 16],
    re: Option<[u8; 32]>,
    minor: u32,
    at_ms: i64,
    msg: &[u8],
) -> Result<(Vec<u8>, Sent), String> {
    if msg.len() > MAX_INNER {
        return Err("the message is too large to send through the Relay".into());
    }
    let body = json!({
        "v": 1, "dir": dir.name(), "id": hex16(&id),
        "from": keys.id().to_hex(), "to": to.device.id().to_hex(),
        "minor": minor, "at": at_ms,
        "re": re.map(|h| h.iter().map(|b| format!("{b:02x}")).collect::<String>()),
        "msg": b64::encode(msg),
    });
    let body = canonical_json(&body).map_err(|e| e.message)?;
    let signed = signed_bytes(dir, &to.mailbox, &body);
    let sig = keys.sign(&signed);
    let plain =
        json!({"from": keys.id().to_hex(), "body": b64::encode(&body), "sig": b64::encode(&sig)});
    let plain = serde_json::to_vec(&plain).map_err(|e| e.to_string())?;
    if plain.len() > MAX_PLAINTEXT {
        return Err("the message is too large to send through the Relay".into());
    }
    let mut padded = vec![0u8; BUCKET];
    padded[..4].copy_from_slice(&(plain.len() as u32).to_be_bytes());
    padded[4..4 + plain.len()].copy_from_slice(&plain);
    let sealed = seal_to_device(to.device, INFO, &aad(&to.mailbox, dir), &padded)
        .map_err(|e| e.to_string())?;
    let mut out = sealed.enc;
    out.extend_from_slice(&sealed.ciphertext);
    debug_assert_eq!(out.len(), SEALED_LEN);
    let hash: [u8; 32] = digest(&SHA256, &signed)
        .as_ref()
        .try_into()
        .expect("32 bytes");
    Ok((out, Sent { id, hash }))
}

/// Steps 1 to 6 of B4 for a call fetched from `mailbox`, accepting `accept` only. `conn` has
/// the device list and the seen table. Nothing is written: the caller records the `id` with
/// [`record_seen`] after the answer is delivered (step 8).
pub fn open(
    me: &DeviceKeys,
    mailbox: &[u8; 32],
    accept: Direction,
    sealed: &[u8],
    conn: &Connection,
    now_ms: i64,
) -> Result<Received, Drop> {
    // 1. The exact size, then the seal, then the padding.
    if sealed.len() != SEALED_LEN {
        return Err(Drop::Unopened);
    }
    let sealed = Sealed {
        enc: sealed[..32].to_vec(),
        ciphertext: sealed[32..].to_vec(),
    };
    let padded = open_from(me, INFO, &aad(mailbox, accept), &sealed).map_err(|_| Drop::Unopened)?;
    if padded.len() != BUCKET {
        return Err(Drop::Unopened);
    }
    let len = u32::from_be_bytes(padded[..4].try_into().expect("4 bytes")) as usize;
    if len > MAX_PLAINTEXT || padded[4 + len..].iter().any(|b| *b != 0) {
        return Err(Drop::Unopened);
    }
    // 2. `{from, body, sig}` and nothing else; only `from` is read.
    let plain: Value = serde_json::from_slice(&padded[4..4 + len]).map_err(|_| Drop::Malformed)?;
    let obj = plain.as_object().ok_or(Drop::Malformed)?;
    if obj.len() != 3 {
        return Err(Drop::Malformed);
    }
    let text = |k: &str| obj.get(k).and_then(Value::as_str);
    let (Some(from), Some(body), Some(sig)) = (text("from"), text("body"), text("sig")) else {
        return Err(Drop::Malformed);
    };
    let from_id = unhex::<16>(from).map(DeviceId).ok_or(Drop::Malformed)?;
    // 3. A current member, and a strict signature over the bytes this receiver builds.
    let device = DeviceList::get(conn, from_id)
        .map_err(|e| Drop::Storage(e.to_string()))?
        .filter(|d| d.is_member())
        .ok_or(Drop::NotAMember)?;
    let body = b64::decode(body).ok_or(Drop::NotAMember)?;
    let sig = b64::decode(sig).ok_or(Drop::NotAMember)?;
    device
        .keys
        .verify_strict(&signed_bytes(accept, mailbox, &body), &sig)
        .map_err(|_| Drop::NotAMember)?;
    // 4. The body, canonical, with every field and the right sender, receiver and direction.
    let value: Value = serde_json::from_slice(&body).map_err(|_| Drop::BadBody("not JSON"))?;
    if canonical_json(&value).ok().as_deref() != Some(&body[..]) {
        return Err(Drop::BadBody("not in canonical form"));
    }
    let b = value.as_object().ok_or(Drop::BadBody("not an object"))?;
    let mut keys: Vec<&str> = b.keys().map(String::as_str).collect();
    keys.sort_unstable();
    if keys != FIELDS {
        return Err(Drop::BadBody("fields"));
    }
    let s = |k: &str| b[k].as_str();
    if b["v"] != json!(1) || s("dir") != Some(accept.name()) {
        return Err(Drop::BadBody("version or direction"));
    }
    if s("from") != Some(from) {
        return Err(Drop::BadBody("from differs"));
    }
    if s("to") != Some(&me.id().to_hex()) {
        return Err(Drop::BadBody("not for this device"));
    }
    let re = match (&b["re"], accept) {
        (Value::Null, Direction::Request) => None,
        (Value::String(h), Direction::Answer) => Some(unhex::<32>(h).ok_or(Drop::BadBody("re"))?),
        _ => return Err(Drop::BadBody("re")),
    };
    let id = s("id").and_then(unhex::<16>).ok_or(Drop::BadBody("id"))?;
    let minor = b["minor"]
        .as_u64()
        .and_then(|m| u32::try_from(m).ok())
        .ok_or(Drop::BadBody("minor"))?;
    let at = b["at"].as_i64().ok_or(Drop::BadBody("at"))?;
    let msg = s("msg")
        .and_then(b64::decode)
        .filter(|m| m.len() <= MAX_INNER)
        .ok_or(Drop::BadBody("msg"))?;
    // 5. The clock.
    if (i128::from(at) - i128::from(now_ms)).abs() > i128::from(WINDOW_MS) {
        return Err(Drop::Clock);
    }
    // 6. Not seen, and room in the table.
    if seen_blocks(conn, from, &id, now_ms).map_err(|e| Drop::Storage(e.to_string()))? {
        return Err(Drop::Seen);
    }
    Ok(Received {
        from: from_id,
        id,
        minor,
        at,
        re,
        msg,
    })
}

pub(crate) const MIGRATION: &str = "
-- The ids of calls answered in the last 20 minutes (ADR-0016 Amendment B, B4), per sender.
CREATE TABLE sync_call_seen (
    sender     TEXT    NOT NULL,
    id         BLOB    NOT NULL,
    expires_at INTEGER NOT NULL,
    PRIMARY KEY (sender, id)
);
CREATE INDEX sync_call_seen_expiry ON sync_call_seen (expires_at);
";

/// Whether step 6 drops a call: its id is live in the table, or a new id wouldn't fit.
fn seen_blocks(
    conn: &Connection,
    sender: &str,
    id: &[u8; 16],
    now_ms: i64,
) -> rusqlite::Result<bool> {
    let seen: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sync_call_seen WHERE sender = ?1 AND id = ?2 AND expires_at >= ?3)",
        params![sender, id.as_slice(), now_ms],
        |r| r.get(0),
    )?;
    if seen {
        return Ok(true);
    }
    let (mine, all): (i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(sender = ?1), 0), COUNT(*) FROM sync_call_seen WHERE expires_at >= ?2",
        params![sender, now_ms],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(mine >= SEEN_PER_SENDER || all >= SEEN_TOTAL)
}

/// Step 8: records `id` once its answer is delivered. Refuses, recording nothing, if it was
/// seen or the table has no room: nothing in it is ever evicted.
pub fn record_seen(
    conn: &Connection,
    sender: DeviceId,
    id: &[u8; 16],
    now_ms: i64,
) -> Result<(), Drop> {
    let s = |e: rusqlite::Error| Drop::Storage(e.to_string());
    let tx =
        rusqlite::Transaction::new_unchecked(conn, TransactionBehavior::Immediate).map_err(s)?;
    tx.execute("DELETE FROM sync_call_seen WHERE expires_at < ?1", [now_ms])
        .map_err(s)?;
    let sender = sender.to_hex();
    if seen_blocks(&tx, &sender, id, now_ms).map_err(s)? {
        return Err(Drop::Seen);
    }
    tx.execute(
        "INSERT INTO sync_call_seen (sender, id, expires_at) VALUES (?1, ?2, ?3)",
        params![sender, id.as_slice(), now_ms + SEEN_KEPT_MS],
    )
    .map_err(s)?;
    tx.commit().map_err(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceKind;
    use dn_store::MigrationSet;

    const NOW: i64 = 1_800_000_000_000;
    const BOX: [u8; 32] = [3; 32];

    struct W {
        node: DeviceKeys,
        laptop: DeviceKeys,
        conn: Connection,
    }

    fn world() -> W {
        let conn =
            dn_store::open_in_memory(&[MigrationSet::new("sync", crate::migrations())]).unwrap();
        let node = DeviceKeys::generate().unwrap();
        let laptop = DeviceKeys::generate().unwrap();
        DeviceList::add(&conn, &node.public(), "Node", DeviceKind::Node, None, 0).unwrap();
        DeviceList::add(
            &conn,
            &laptop.public(),
            "Laptop",
            DeviceKind::Desktop,
            None,
            1,
        )
        .unwrap();
        W { node, laptop, conn }
    }

    fn request(w: &W, id: u8, at: i64, msg: &[u8]) -> Vec<u8> {
        let to = To {
            device: &w.node.public(),
            mailbox: BOX,
        };
        build(
            &w.laptop,
            Direction::Request,
            &to,
            [id; 16],
            None,
            2,
            at,
            msg,
        )
        .unwrap()
        .0
    }

    fn node_opens(w: &W, sealed: &[u8]) -> Result<Received, Drop> {
        open(&w.node, &BOX, Direction::Request, sealed, &w.conn, NOW)
    }

    #[test]
    fn a_request_arrives_whole_and_every_call_is_the_same_size() {
        let w = world();
        let a = request(&w, 1, NOW, b"hi");
        let b = request(&w, 2, NOW, &[7; 10_000]);
        assert_eq!((a.len(), b.len()), (SEALED_LEN, SEALED_LEN));
        let r = node_opens(&w, &a).unwrap();
        assert_eq!(
            (r.msg.as_slice(), r.id, r.minor, r.re),
            (&b"hi"[..], [1; 16], 2, None)
        );
        assert_eq!(r.from, w.laptop.id());
    }

    #[test]
    fn an_answer_names_the_request_it_answers() {
        let w = world();
        let to = To {
            device: &w.node.public(),
            mailbox: BOX,
        };
        let (_, sent) = build(
            &w.laptop,
            Direction::Request,
            &to,
            [9; 16],
            None,
            2,
            NOW,
            b"q",
        )
        .unwrap();
        let back = To {
            device: &w.laptop.public(),
            mailbox: [4; 32],
        };
        let (ans, _) = build(
            &w.node,
            Direction::Answer,
            &back,
            [9; 16],
            Some(sent.hash),
            2,
            NOW,
            b"a",
        )
        .unwrap();
        let r = open(&w.laptop, &[4; 32], Direction::Answer, &ans, &w.conn, NOW).unwrap();
        assert_eq!((r.re, r.id), (Some(sent.hash), [9; 16]));
        // A request isn't accepted where answers are, nor the reverse.
        let req = request(&w, 1, NOW, b"x");
        assert_eq!(
            open(&w.laptop, &[4; 32], Direction::Answer, &req, &w.conn, NOW),
            Err(Drop::Unopened)
        );
    }

    #[test]
    fn step_1_refuses_other_sizes_mailboxes_directions_and_changed_bytes() {
        let w = world();
        let ok = request(&w, 1, NOW, b"x");
        assert_eq!(node_opens(&w, &ok[1..]), Err(Drop::Unopened));
        let mut longer = ok.clone();
        longer.push(0);
        assert_eq!(node_opens(&w, &longer), Err(Drop::Unopened));
        let mut flipped = ok.clone();
        flipped[100] ^= 1;
        assert_eq!(node_opens(&w, &flipped), Err(Drop::Unopened));
        // Another mailbox id.
        assert_eq!(
            open(&w.node, &[5; 32], Direction::Request, &ok, &w.conn, NOW),
            Err(Drop::Unopened)
        );
        // Another receiver.
        assert_eq!(
            open(&w.laptop, &BOX, Direction::Request, &ok, &w.conn, NOW),
            Err(Drop::Unopened)
        );
    }

    /// Seals `plain` as the sender would, with `padded` as given.
    fn seal_raw(w: &W, padded: Vec<u8>) -> Vec<u8> {
        let s = seal_to_device(
            &w.node.public(),
            INFO,
            &aad(&BOX, Direction::Request),
            &padded,
        )
        .unwrap();
        [s.enc, s.ciphertext].concat()
    }

    fn pad(plain: &[u8], len: u32) -> Vec<u8> {
        let mut p = vec![0u8; BUCKET];
        p[..4].copy_from_slice(&len.to_be_bytes());
        p[4..4 + plain.len()].copy_from_slice(plain);
        p
    }

    #[test]
    fn step_1_refuses_bad_padding() {
        let w = world();
        let plain = b"{}";
        assert_eq!(
            node_opens(&w, &seal_raw(&w, pad(plain, 65_533))),
            Err(Drop::Unopened)
        );
        let mut dirty = pad(plain, 2);
        dirty[BUCKET - 1] = 1;
        assert_eq!(node_opens(&w, &seal_raw(&w, dirty)), Err(Drop::Unopened));
        // A fine length with a plaintext that isn't the call shape is step 2's.
        assert_eq!(
            node_opens(&w, &seal_raw(&w, pad(plain, 2))),
            Err(Drop::Malformed)
        );
        let extra = br#"{"body":"","from":"00000000000000000000000000000000","sig":"","x":1}"#;
        assert_eq!(
            node_opens(&w, &seal_raw(&w, pad(extra, extra.len() as u32))),
            Err(Drop::Malformed)
        );
    }

    #[test]
    fn step_3_refuses_strangers_removed_devices_and_forgeries_before_reading_anything() {
        let w = world();
        // A device that isn't in the list.
        let stranger = DeviceKeys::generate().unwrap();
        let to = To {
            device: &w.node.public(),
            mailbox: BOX,
        };
        let call = build(
            &stranger,
            Direction::Request,
            &to,
            [1; 16],
            None,
            2,
            NOW,
            b"x",
        )
        .unwrap()
        .0;
        assert_eq!(node_opens(&w, &call), Err(Drop::NotAMember));
        // A removed one.
        let ok = request(&w, 2, NOW, b"x");
        DeviceList::remove(&w.conn, w.laptop.id(), NOW).unwrap();
        assert_eq!(node_opens(&w, &ok), Err(Drop::NotAMember));
    }

    #[test]
    fn step_3_refuses_a_signature_for_another_mailbox_or_direction() {
        let w = world();
        // Signed for another mailbox id, but sealed to this one.
        let other = To {
            device: &w.node.public(),
            mailbox: [8; 32],
        };
        let (c, _) = build(
            &w.laptop,
            Direction::Request,
            &other,
            [1; 16],
            None,
            2,
            NOW,
            b"x",
        )
        .unwrap();
        // It can't even open: the mailbox is in the associated data.
        assert_eq!(node_opens(&w, &c), Err(Drop::Unopened));
        // A body signed under the answer label, sealed as a request.
        let mut body = Vec::new();
        let b = json!({"v":1,"dir":"request","id":hex16(&[1;16]),"from":w.laptop.id().to_hex(),
            "to":w.node.id().to_hex(),"minor":2,"at":NOW,"re":null,"msg":""});
        body.extend(canonical_json(&b).unwrap());
        let wrong = w.laptop.sign(&signed_bytes(Direction::Answer, &BOX, &body));
        let plain = serde_json::to_vec(&json!({"from": w.laptop.id().to_hex(),
            "body": b64::encode(&body), "sig": b64::encode(&wrong)}))
        .unwrap();
        assert_eq!(
            node_opens(&w, &seal_raw(&w, pad(&plain, plain.len() as u32))),
            Err(Drop::NotAMember)
        );
    }

    /// A call whose body is `b`, signed correctly by the laptop.
    fn call_with(w: &W, body: &[u8]) -> Vec<u8> {
        let sig = w.laptop.sign(&signed_bytes(Direction::Request, &BOX, body));
        let plain = serde_json::to_vec(&json!({"from": w.laptop.id().to_hex(),
            "body": b64::encode(body), "sig": b64::encode(&sig)}))
        .unwrap();
        seal_raw(w, pad(&plain, plain.len() as u32))
    }

    fn good_body(w: &W) -> Value {
        json!({"v":1,"dir":"request","id":hex16(&[1;16]),"from":w.laptop.id().to_hex(),
            "to":w.node.id().to_hex(),"minor":2,"at":NOW,"re":null,"msg":""})
    }

    #[test]
    fn step_4_refuses_a_body_that_isnt_exactly_what_it_should_be() {
        let w = world();
        let canon = |v: &Value| canonical_json(v).unwrap();
        assert!(node_opens(&w, &call_with(&w, &canon(&good_body(&w)))).is_ok());
        // Not canonical (spaces).
        let spaced = serde_json::to_vec_pretty(&good_body(&w)).unwrap();
        assert!(matches!(
            node_opens(&w, &call_with(&w, &spaced)),
            Err(Drop::BadBody(_))
        ));
        for (k, v) in [
            ("v", json!(2)),
            ("dir", json!("answer")),
            ("from", json!(DeviceKeys::generate().unwrap().id().to_hex())),
            ("to", json!(w.laptop.id().to_hex())),
            ("re", json!(hex16(&[1; 16]).repeat(2))),
            ("id", json!("zz")),
        ] {
            let mut b = good_body(&w);
            b[k] = v;
            assert!(
                matches!(
                    node_opens(&w, &call_with(&w, &canon(&b))),
                    Err(Drop::BadBody(_))
                ),
                "{k}"
            );
        }
        // A missing and an extra field.
        let mut b = good_body(&w);
        b.as_object_mut().unwrap().remove("minor");
        assert!(matches!(
            node_opens(&w, &call_with(&w, &canon(&b))),
            Err(Drop::BadBody(_))
        ));
        let mut b = good_body(&w);
        b["extra"] = json!(1);
        assert!(matches!(
            node_opens(&w, &call_with(&w, &canon(&b))),
            Err(Drop::BadBody(_))
        ));
    }

    #[test]
    fn step_5_refuses_a_call_more_than_ten_minutes_off_either_way() {
        let w = world();
        assert!(node_opens(&w, &request(&w, 1, NOW - WINDOW_MS, b"x")).is_ok());
        assert_eq!(
            node_opens(&w, &request(&w, 2, NOW - WINDOW_MS - 1, b"x")),
            Err(Drop::Clock)
        );
        assert_eq!(
            node_opens(&w, &request(&w, 3, NOW + WINDOW_MS + 1, b"x")),
            Err(Drop::Clock)
        );
    }

    #[test]
    fn step_6_and_8_a_call_is_answered_once_and_the_table_never_evicts() {
        let w = world();
        let c = request(&w, 1, NOW, b"x");
        let r = node_opens(&w, &c).unwrap();
        // Nothing is recorded until the answer is delivered: a crash leaves it unseen.
        assert!(node_opens(&w, &c).is_ok());
        record_seen(&w.conn, r.from, &r.id, NOW).unwrap();
        assert_eq!(node_opens(&w, &c), Err(Drop::Seen));
        assert_eq!(record_seen(&w.conn, r.from, &r.id, NOW), Err(Drop::Seen));
        // After 20 minutes it is forgotten (and the call would be too old by then anyway).
        assert!(
            open(
                &w.node,
                &BOX,
                Direction::Request,
                &request(&w, 1, NOW + SEEN_KEPT_MS, b"x"),
                &w.conn,
                NOW + SEEN_KEPT_MS + 1
            )
            .is_ok()
        );
        // 128 per sender, then it refuses and keeps what it has.
        for n in 2..=128u8 {
            record_seen(&w.conn, r.from, &[n; 16], NOW).unwrap();
        }
        let count = |c: &Connection| -> i64 {
            c.query_row("SELECT COUNT(*) FROM sync_call_seen", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(count(&w.conn), 128);
        assert_eq!(
            record_seen(&w.conn, r.from, &[200; 16], NOW),
            Err(Drop::Seen)
        );
        assert_eq!(
            node_opens(&w, &request(&w, 200, NOW, b"x")),
            Err(Drop::Seen)
        );
        assert_eq!(count(&w.conn), 128);
    }

    #[test]
    fn the_total_cap_holds_across_senders() {
        let w = world();
        for n in 0..SEEN_TOTAL {
            let who = format!("{n:032x}");
            w.conn
                .execute(
                    "INSERT INTO sync_call_seen (sender, id, expires_at) VALUES (?1, ?2, ?3)",
                    params![who, [1u8; 16].as_slice(), NOW + 1000],
                )
                .unwrap();
        }
        assert_eq!(node_opens(&w, &request(&w, 1, NOW, b"x")), Err(Drop::Seen));
    }

    #[test]
    fn the_seen_table_survives_a_restart() {
        let dir = std::env::temp_dir().join(format!("dn-call-seen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("db.sqlite");
        let sets = [MigrationSet::new("sync", crate::migrations())];
        let id = DeviceId([5; 16]);
        {
            let conn = dn_store::open(&path, &sets).unwrap();
            record_seen(&conn, id, &[1; 16], NOW).unwrap();
        }
        let conn = dn_store::open(&path, &sets).unwrap();
        assert_eq!(record_seen(&conn, id, &[1; 16], NOW), Err(Drop::Seen));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_message_over_16_kib_isnt_built() {
        let w = world();
        let to = To {
            device: &w.node.public(),
            mailbox: BOX,
        };
        assert!(
            build(
                &w.laptop,
                Direction::Request,
                &to,
                [1; 16],
                None,
                2,
                NOW,
                &vec![0; MAX_INNER + 1]
            )
            .is_err()
        );
        assert!(
            build(
                &w.laptop,
                Direction::Request,
                &to,
                [1; 16],
                None,
                2,
                NOW,
                &vec![0; MAX_INNER]
            )
            .is_ok()
        );
    }
}
