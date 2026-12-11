//! `dn-held-answer v1`: a paired desktop's answer to a held call on a Node (ADR-0014 action
//! item 7; design note "Connect on the Node", section 3a), a kind of signed message on the
//! envelope in [`crate::signed`]. One code for both ends: the desktop builds its body
//! ([`AnswerBody`]) and signs it ([`AnswerBody::sign`]); the Node checks a received one
//! ([`verify`]).
//!
//! The answer names the call and carries the SHA-256 of what the desktop showed the person
//! ([`call_sha256`]): the capability, its exact arguments and where their content came from.
//! The Node computes the same from its own row and refuses an answer that differs.
//!
//! **The Node applies it with [`crate::signed::apply`]**, in the transaction that also marks
//! the call answered, so a nonce is spent once, a removed device's answer applies nothing,
//! and two answers racing settle the call once. `replaces` is unused: it must be null.
//! The 10-minute window covers the message only; the call's own expiry is checked again
//! when it is answered and when it runs.

use crate::devices::DeviceKind;
use crate::identity::{DeviceId, DeviceKeys};
use crate::signed::{self, Ctx, Envelope, Kind, lower_hex};
use aws_lc_rs::digest::{SHA256, digest};
use serde::Deserialize;
use serde_json::{Value, json};

/// The most an answer may be: it is a few hundred bytes.
pub const MAX_MESSAGE: usize = 1024;

/// The most a held call's id may be, in characters.
const MAX_ID: usize = 64;

/// `dn-held-answer v1`, signed by a desktop. (A phone's answer comes with its key kind,
/// ADR-0019; until then a phone isn't a signer.)
pub struct HeldAnswer;

impl Kind for HeldAnswer {
    const LABEL: &'static str = "dn-held-answer";
    const MAX_MESSAGE: usize = MAX_MESSAGE;
    const SIGNERS: &'static [DeviceKind] = &[DeviceKind::Desktop];
    type Payload = Payload;
    fn parse(fields: Value) -> Result<Payload, String> {
        let p: Wire = serde_json::from_value(fields).map_err(|e| e.to_string())?;
        if p.approval.is_empty()
            || p.approval.len() > MAX_ID
            || !p
                .approval
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
        {
            return Err("`approval` isn't a held call's id".into());
        }
        let allow = match p.decision.as_str() {
            "allow" => true,
            "deny" => false,
            _ => return Err("`decision` is `allow` or `deny`".into()),
        };
        Ok(Payload {
            approval: p.approval,
            call_sha256: lower_hex::<32>(&p.call_sha256, "call_sha256")?,
            allow,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    approval: String,
    call_sha256: String,
    decision: String,
}

/// What an answer says, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payload {
    /// The held call's id.
    pub approval: String,
    /// What the desktop showed, hashed ([`call_sha256`]).
    pub call_sha256: [u8; 32],
    pub allow: bool,
}

/// SHA-256 of a held call as a person is shown it: its id, the capability, the exact
/// arguments text and the origins of their content (sorted, each once). Each part is length
/// prefixed, so no two calls frame to the same bytes.
pub fn call_sha256(approval: &str, tool: &str, arguments: &str, origins: &[String]) -> [u8; 32] {
    let mut origins: Vec<&str> = origins.iter().map(String::as_str).collect();
    origins.sort_unstable();
    origins.dedup();
    let mut bytes = b"dn-held-call v1".to_vec();
    let mut part = |text: &str| {
        bytes.extend(u32::try_from(text.len()).unwrap_or(u32::MAX).to_be_bytes());
        bytes.extend(text.as_bytes());
    };
    part(approval);
    part(tool);
    part(arguments);
    for o in origins {
        part(o);
    }
    let mut h = [0u8; 32];
    h.copy_from_slice(digest(&SHA256, &bytes).as_ref());
    h
}

/// The signed fields of one answer, as a desktop writes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnswerBody {
    pub node: DeviceId,
    pub signer: DeviceId,
    /// Unix milliseconds, this desktop's clock.
    pub signed_at: i64,
    /// Fresh random bytes for each answer.
    pub nonce: [u8; 16],
    pub approval: String,
    pub call_sha256: [u8; 32],
    pub allow: bool,
}

impl AnswerBody {
    pub fn to_json(&self) -> Value {
        json!({
            "node": self.node.to_hex(),
            "signer": self.signer.to_hex(),
            "signed_at": self.signed_at,
            "nonce": hex(&self.nonce),
            "replaces": null,
            "approval": self.approval,
            "call_sha256": hex(&self.call_sha256),
            "decision": if self.allow { "allow" } else { "deny" },
        })
    }

    /// The bytes and their signature by `keys`.
    pub fn sign(&self, keys: &DeviceKeys) -> Result<(Vec<u8>, [u8; 64]), String> {
        signed::sign::<HeldAnswer>(keys, &self.to_json())
    }
}

/// Steps 1 to 4 of the envelope, then the kind's own: `replaces` is null.
pub fn verify(
    message: &[u8],
    signature: &[u8],
    ctx: &Ctx<'_>,
) -> Result<(Envelope, Payload), signed::Refusal> {
    let (envelope, payload) = signed::verify::<HeldAnswer>(message, signature, ctx)?;
    if envelope.replaces.is_some() {
        return Err(signed::Refusal::Malformed(
            "an answer replaces nothing".into(),
        ));
    }
    Ok((envelope, payload))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::DeviceList;

    const NOW: i64 = 1_000_000_000;
    const APPROVAL: &str = "0b9f5a0e-3c1d-4d6e-9a54-5f2d8c1a7b11";

    struct World {
        conn: rusqlite::Connection,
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
            let (node, laptop, phone) = (
                DeviceKeys::generate().unwrap(),
                DeviceKeys::generate().unwrap(),
                DeviceKeys::generate().unwrap(),
            );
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
            DeviceList::add(&conn, &phone.public(), "Phone", DeviceKind::Phone, None, 1).unwrap();
            Self {
                conn,
                node,
                laptop,
                phone,
            }
        }

        fn body(&self, signer: &DeviceKeys) -> AnswerBody {
            AnswerBody {
                node: self.node.id(),
                signer: signer.id(),
                signed_at: NOW - 1_000,
                nonce: [7; 16],
                approval: APPROVAL.into(),
                call_sha256: call_sha256(APPROVAL, "plugin.brief.send_mail", "{}", &[]),
                allow: true,
            }
        }

        fn check(&self, body: &Value, keys: &DeviceKeys) -> Result<Payload, String> {
            let (m, s) = signed::sign::<HeldAnswer>(keys, body).unwrap();
            let ctx = Ctx {
                node: self.node.id(),
                devices: &self.conn,
                now_ms: NOW,
            };
            verify(&m, &s, &ctx)
                .map(|(_, p)| p)
                .map_err(|e| e.to_string())
        }
    }

    #[test]
    fn a_desktops_answer_reads_back_and_a_phones_or_a_changed_one_doesnt() {
        let w = World::new();
        let p = w.check(&w.body(&w.laptop).to_json(), &w.laptop).unwrap();
        assert_eq!(p.approval, APPROVAL);
        assert!(p.allow);
        // Until its key kind exists (ADR-0019), a phone signs no answer.
        assert!(w.check(&w.body(&w.phone).to_json(), &w.phone).is_err());
        // Anything the kind doesn't know, a bad decision, a replaces and a bad id are refused.
        let ok = w.body(&w.laptop).to_json();
        for (field, value) in [
            ("extra", json!(1)),
            ("decision", json!("maybe")),
            ("replaces", json!("00".repeat(16))),
            ("approval", json!("../x")),
            ("call_sha256", json!("AB".repeat(32))),
        ] {
            let mut bad = ok.clone();
            bad[field] = value;
            assert!(w.check(&bad, &w.laptop).is_err(), "{field}");
        }
    }

    #[test]
    fn the_call_hash_covers_each_part_and_no_two_framings_agree() {
        let base = call_sha256("a", "t", "{}", &["mcp:x".into()]);
        assert_ne!(base, call_sha256("b", "t", "{}", &["mcp:x".into()]));
        assert_ne!(base, call_sha256("a", "u", "{}", &["mcp:x".into()]));
        assert_ne!(base, call_sha256("a", "t", "{ }", &["mcp:x".into()]));
        assert_ne!(base, call_sha256("a", "t", "{}", &[]));
        // Order and repeats of origins don't matter; a part moved across a border does.
        assert_eq!(
            call_sha256(
                "a",
                "t",
                "{}",
                &["mcp:y".into(), "mcp:x".into(), "mcp:y".into()]
            ),
            call_sha256("a", "t", "{}", &["mcp:x".into(), "mcp:y".into()])
        );
        assert_ne!(
            call_sha256("ab", "c", "{}", &[]),
            call_sha256("a", "bc", "{}", &[])
        );
    }

    #[test]
    fn a_desktop_hashes_the_arguments_string_exactly_as_it_received_it() {
        let item = |arguments: &str| crate::transport::HeldItem {
            id: APPROVAL.into(),
            plugin: "brief".into(),
            job: "morning".into(),
            tool: "plugin.brief.send_mail".into(),
            summary: "Send an email".into(),
            arguments: arguments.into(),
            arguments_sha256: String::new(),
            origins: vec!["mcp:b".into(), "mcp:a".into()],
            created_at: 0,
            expires_at: None,
        };
        let received = r#"{"to": ["ana@example.com"],  "n": 1.50}"#;
        // The Node's side: its row's text, its origins sorted.
        let node = call_sha256(
            APPROVAL,
            "plugin.brief.send_mail",
            received,
            &["mcp:a".into(), "mcp:b".into()],
        );
        assert_eq!(item(received).call_sha256(), node);
        // The same JSON written another way (spacing, a number's form) is another call.
        for rewritten in [
            r#"{"to":["ana@example.com"],"n":1.5}"#,
            r#"{"n": 1.50, "to": ["ana@example.com"]}"#,
        ] {
            assert_ne!(item(rewritten).call_sha256(), node, "{rewritten}");
        }
    }
}
