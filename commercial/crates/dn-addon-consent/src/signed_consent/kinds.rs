// SPDX-License-Identifier: Elastic-2.0
//! The signed-message envelope's kinds together on a Node (ADR-0014 §6a): the add-on
//! consent beside a kind for these tests only, sharing the nonce table and its caps. The
//! envelope itself (`Kind`, `sign`, `verify`, `signer_holds`) is [`dn_sync_engine::signed`], with
//! its own tests; these need the consent, which is this crate's.

use crate::signed_consent as consent;
use crate::signed_consent::test_util;
use dn_store::{Connection, MigrationSet};
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::identity::DeviceKeys;
use dn_sync_engine::signed::{
    ApplyRefusal, Ctx, Kind, NONCES_PER_SIGNER, Nonce, Refusal, sign, signer_holds, verify,
};
use serde::Deserialize;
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
        dn_sync_engine::signed::apply::<ApplyRefusal>(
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
    consent::hex(&n.to_be_bytes())
}

/// The add-on consent's label isn't the test kind's: a consent-labelled message is
/// malformed as a ping.
#[test]
fn another_kinds_label_is_malformed() {
    let w = World::new();
    let (m, s) = sign::<consent::AddonConsent>(&w.laptop, &w.ping(&w.laptop, 3, "x")).unwrap();
    assert!(matches!(
        verify::<Ping>(&m, &s, &w.ctx()),
        Err(Refusal::Malformed(why)) if why.contains("dn-test-ping v1")
    ));
}

/// The nonce table is shared: a nonce the laptop used for an add-on's consent is
/// `replayed` as a ping, and the other way round.
#[test]
fn a_nonce_used_under_one_label_is_replayed_under_another() {
    let w = World::new();
    let diary = test_util::diary();
    let mut body = test_util::consent_body(w.node.id(), w.laptop.id(), &diary, NOW - 5_000);
    body["nonce"] = json!(hex(7));
    let (m, s) = test_util::signed(&w.laptop, &body);
    let ctx = consent::VerifyCtx {
        node: w.node.id(),
        devices: &w.conn,
        now_ms: NOW,
        addons: std::slice::from_ref(&diary),
    };
    let v = consent::verify_consent(&m, &s, &ctx).unwrap();
    crate::consent::apply_consent(&w.conn, &v.consent, NOW, |_| true, || {}).unwrap();
    assert_eq!(
        w.apply_ping(&w.laptop, &w.ping(&w.laptop, 7, "x")),
        Err("replayed".into())
    );
    // The other way: a ping's nonce, then a consent with it.
    w.apply_ping(&w.laptop, &w.ping(&w.laptop, 8, "x")).unwrap();
    body["nonce"] = json!(hex(8));
    body["replaces"] = json!(hex(7));
    let (m, s) = test_util::signed(&w.laptop, &body);
    let v = consent::verify_consent(&m, &s, &ctx).unwrap();
    assert_eq!(
        crate::consent::apply_consent(&w.conn, &v.consent, NOW, |_| true, || {}),
        Err(crate::consent::ConsentRefusal::Replayed)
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
    let diary = test_util::diary();
    let body = test_util::consent_body(w.node.id(), w.laptop.id(), &diary, NOW - 5_000);
    let (m, s) = test_util::signed(&w.laptop, &body);
    let ctx = consent::VerifyCtx {
        node: w.node.id(),
        devices: &w.conn,
        now_ms: NOW,
        addons: std::slice::from_ref(&diary),
    };
    let v = consent::verify_consent(&m, &s, &ctx).unwrap();
    crate::consent::apply_consent(&w.conn, &v.consent, NOW, |_| true, || {}).unwrap();
    assert_eq!(
        w.apply_ping(&w.laptop, &w.ping(&w.laptop, 1, "x")),
        Err("too_many".into())
    );
    // The phone has room of its own.
    w.apply_ping(&w.phone, &w.ping(&w.phone, 1, "x")).unwrap();
}

/// The membership check inside the transaction, for the consent: a desktop member holds,
/// a Node doesn't.
#[test]
fn only_a_desktop_member_holds_for_a_consent() {
    let w = World::new();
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
