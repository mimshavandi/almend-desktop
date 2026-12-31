// SPDX-License-Identifier: Elastic-2.0
//! The consent's checks, each refusal by its code, on a Node's device list in memory.

use super::test_util::*;
use super::*;
use dn_plugin_api::PermissionRequest as R;
use dn_plugin_api::canonical_json;
use dn_store::MigrationSet;
use dn_sync::devices::DeviceList;
use dn_sync_engine::signed::WINDOW_MS;
use serde_json::{Value, json};

/// The Node's clock in these tests.
const NOW: i64 = 1_000_000_000;
/// When the laptop and the phone joined.
const ADDED: i64 = 1_000;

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
            addons: vec![diary()],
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

    /// The laptop's consent for diary, five seconds old.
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
    let diary = &w.addons[0];
    assert_eq!(
        v.consent,
        SignedConsent {
            plugin: diary.id.clone(),
            signer: w.laptop.id().to_hex(),
            signed_at: NOW - 5_000,
            version: "1.0.0".into(),
            manifest_sha256: manifest_sha256(diary),
            nonce: 0x00112233445566778899aabbccddeeff_u128.to_be_bytes(),
            replaces: None,
            message: m.clone(),
            signature: s.to_vec(),
        }
    );
    let g = &v.grants;
    assert!(g.enabled && g.plugin == diary.id);
    assert_eq!(g.permissions.len(), 4);
    assert_eq!(
        g.permissions[0],
        SignedPermission {
            request_sha256: permission_request_sha256(diary.api_major, &R::Memory),
            allowed: true,
            scope: crate::load::SignedScope::None,
        }
    );
    assert!(!g.permissions[3].allowed);
    assert_eq!(
        g.origins,
        vec![SignedOrigin {
            origin: OriginId::mcp("google-gmail").unwrap(),
            request_sha256: permission_request_sha256(diary.api_major, &gmail_tools()),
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
    crate::consent::apply_consent(
        &w.conn,
        &verify_consent(&m, &s, &w.ctx()).unwrap().consent,
        NOW,
        |_| true,
        || {},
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
    b["addon"] = json!("diary");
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
    // 16 KiB, as over the Relay (ADR-0016): one byte more is refused.
    assert_eq!(MAX_MESSAGE, 16 * 1024);
    let big = vec![b'{'; 16 * 1024 + 1];
    let s = w.laptop.sign(&big);
    let e = verify_consent(&big, &s, &w.ctx()).unwrap_err();
    assert_eq!(e.code(), "malformed");
    assert!(e.to_string().contains("the most is"), "{e}");
    // At the cap it is parsed (and refused for what it is, not for its size).
    let at_cap = vec![b'{'; 16 * 1024];
    let s = w.laptop.sign(&at_cap);
    let e = verify_consent(&at_cap, &s, &w.ctx()).unwrap_err();
    assert!(!e.to_string().contains("the most is"), "{e}");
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
            Box::new(|b| b["permissions"][0]["scope"] = json!({"kind": "chats", "scope": "all"})),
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
            Box::new(|b| b["addon"] = json!("Diary")),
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
                let mut m = b"dn-addon-consent v1\n".to_vec();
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
            good.replacen("{\"addon\":\"diary\",", "{", 1).replacen(
                "\"version\"",
                "\"addon\":\"diary\",\"version\"",
                1,
            ),
        ),
        (
            "a key twice",
            good.replacen(
                "{\"addon\":\"diary\",",
                "{\"addon\":\"diary\",\"addon\":\"diary\",",
                1,
            ),
        ),
        (
            "an escape that isn't needed",
            good.replacen("\"diary\"", "\"\\u0074win\"", 1),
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
    let diary = &w.addons[0];
    let mut b = w.body();
    // The same version with another manifest.
    b["manifest_sha256"] = json!(hex(&[7; 32]));
    assert_eq!(code(w.check(&w.laptop, &b)), Some("manifest_changed"));
    let cases: Vec<(&str, Edit<'_>)> = vec![
        (
            "a request it doesn't make",
            Box::new(|b| {
                b["permissions"][1]["request_sha256"] =
                    json!(request_hex(diary, &network("evil.example.com")))
            }),
        ),
        (
            "its hash under another API major",
            Box::new(|b| {
                b["permissions"][0]["request_sha256"] = json!(hex(&permission_request_sha256(
                    diary.api_major + 1,
                    &R::Memory
                )))
            }),
        ),
        (
            "an origin bound to a request that doesn't declare it",
            Box::new(|b| b["origins"][0]["request_sha256"] = json!(request_hex(diary, &R::Memory))),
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
    crate::consent::apply_consent(&w.conn, &v.consent, NOW, |_| true, || {}).unwrap();
    crate::consent::signed_consent(&w.conn, &w.addons[0].id)
        .unwrap()
        .unwrap()
}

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

/// The desktop's builder writes the same signed fields as the hand-written body, and what it
/// signs passes the Node's checks with the grants it decided.
#[test]
fn a_consent_built_on_the_desktop_is_the_one_the_node_verifies() {
    let w = World::new();
    let diary = &w.addons[0];
    let mut c = ConsentBody::new(
        w.node.id(),
        w.laptop.id(),
        diary,
        NOW - 5_000,
        0x00112233445566778899aabbccddeeff_u128.to_be_bytes(),
        None,
    );
    for r in &diary.permissions {
        let (allowed, scope) = match r.permission() {
            Permission::ChatsRead => (false, SignedScope::Chats(dn_plugin_api::ChatScope::All)),
            _ => (true, SignedScope::None),
        };
        c.decide(diary, r, allowed, scope);
    }
    c.allow_origin(
        diary,
        &gmail_tools(),
        OriginId::mcp("google-gmail").unwrap(),
        true,
    );
    assert_eq!(c.to_json().unwrap(), w.body());
    let (m, s) = c.sign(&w.laptop).unwrap();
    let v = verify_consent(&m, &s, &w.ctx()).unwrap();
    assert_eq!(v.grants, w.check(&w.laptop, &w.body()).unwrap().grants);
    // `replaces` is written as the nonce's hex.
    c.replaces = Some(c.nonce);
    c.nonce = [0xff; 16];
    assert_eq!(c.to_json().unwrap()["replaces"], json!(NONCE));
}
