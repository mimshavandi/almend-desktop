// SPDX-License-Identifier: Elastic-2.0
use crate::server::{self, ServerBody};
use crate::signin::{self, CallbackBody, SigninBody};
use crate::{MAX_EMBEDDED_PERCENT, MAX_MESSAGE, Refusal, hex, remove};
use dn_store::MigrationSet;
use dn_sync::devices::{DeviceKind, DeviceList};
use dn_sync::identity::DeviceKeys;
use dn_sync_engine::signed::Ctx;

const NOW: i64 = 1_000_000_000;
const ADDED: i64 = 1_000;
/// The catalogue as shipped with the desktop app, whose size the cap must leave room for.
const SHIPPED: &str = include_str!("../../../../apps/desktop/connect/catalogue.json");

struct World {
    conn: dn_store::Connection,
    node: DeviceKeys,
    laptop: DeviceKeys,
    phone: DeviceKeys,
    /// Stands for the owner's catalogue key.
    catalogue_key: DeviceKeys,
    catalogue_public: [u8; 32],
}

impl World {
    fn new() -> Self {
        let conn = dn_store::open_in_memory(&[
            MigrationSet::new("sync", dn_sync::migrations()),
            MigrationSet::new("connect", crate::store::migrations()),
        ])
        .unwrap();
        let (node, laptop, phone, catalogue_key) = (
            DeviceKeys::generate().unwrap(),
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
        let catalogue_public = catalogue_key.public().ed25519;
        Self {
            conn,
            node,
            laptop,
            phone,
            catalogue_key,
            catalogue_public,
        }
    }

    fn ctx(&self) -> Ctx<'_> {
        Ctx {
            node: self.node.id(),
            devices: &self.conn,
            now_ms: NOW,
        }
    }

    fn vctx(&self, last_serial: u64) -> server::VerifyCtx<'_> {
        server::VerifyCtx {
            envelope: self.ctx(),
            catalogue_key: &self.catalogue_public,
            last_serial,
        }
    }

    /// `text` signed by the catalogue key, as a server message's two catalogue fields.
    fn signed_catalogue(&self, text: &str) -> (String, String) {
        (
            text.to_owned(),
            hex(&self.catalogue_key.sign(text.as_bytes())),
        )
    }

    fn body(&self, catalogue: &str, entry: &str) -> ServerBody {
        let (catalogue, catalogue_sig) = self.signed_catalogue(catalogue);
        ServerBody {
            node: self.node.id(),
            signer: self.laptop.id(),
            signed_at: NOW - 1_000,
            nonce: [1; 16],
            replaces: None,
            catalogue,
            catalogue_sig,
            entry: entry.into(),
            client_id: None,
            tools_off: vec!["delete_issue".into(), "update_issue".into()],
        }
    }

    fn check(
        &self,
        b: &ServerBody,
        by: &DeviceKeys,
        last: u64,
    ) -> Result<server::Verified, Refusal> {
        let (m, s) = b.sign(by).unwrap();
        server::verify(&m, &s, &self.vctx(last))
    }
}

fn code<T: std::fmt::Debug>(r: Result<T, Refusal>) -> &'static str {
    r.unwrap_err().code()
}

#[test]
fn a_server_from_a_current_desktop_is_taken_from_the_signed_entry() {
    let w = World::new();
    let b = w.body(SHIPPED, "linear");
    let v = w.check(&b, &w.laptop, 0).unwrap();
    assert_eq!(v.entry.id, "linear");
    assert!(v.entry.server.url.starts_with("https://"));
    assert_eq!(v.tools_off, vec!["delete_issue", "update_issue"]);
    assert_eq!(v.envelope.nonce, [1; 16]);
    // The same serial again is fine (a re-send); the desktop's fields add nothing to it.
    assert!(w.check(&b, &w.laptop, v.serial).is_ok());
}

#[test]
fn a_server_message_is_refused_for_each_way_it_can_be_wrong() {
    let w = World::new();
    let ok = w.body(SHIPPED, "linear");

    // A phone can't sign it; neither can a device that was removed.
    let mut by_phone = ok.clone();
    by_phone.signer = w.phone.id();
    assert_eq!(code(w.check(&by_phone, &w.phone, 0)), "not_a_desktop");
    DeviceList::remove(&w.conn, w.laptop.id(), NOW - 10).unwrap();
    assert_eq!(code(w.check(&ok, &w.laptop, 0)), "not_a_member");

    let w = World::new();
    // Another Node, an old time.
    let mut b = w.body(SHIPPED, "linear");
    b.node = w.laptop.id();
    assert_eq!(code(w.check(&b, &w.laptop, 0)), "wrong_node");
    let mut b = w.body(SHIPPED, "linear");
    b.signed_at = NOW - 11 * 60 * 1000;
    assert_eq!(code(w.check(&b, &w.laptop, 0)), "clock");

    // A catalogue signed by another key, or changed after it was signed.
    let mut b = w.body(SHIPPED, "linear");
    b.catalogue_sig = hex(&w.laptop.sign(SHIPPED.as_bytes()));
    assert_eq!(code(w.check(&b, &w.laptop, 0)), "catalogue_signature");
    let mut b = w.body(SHIPPED, "linear");
    b.catalogue = SHIPPED.replacen("https://mcp.linear.app", "https://mcp.evil.example", 1);
    assert_eq!(code(w.check(&b, &w.laptop, 0)), "catalogue_signature");

    // A lower serial than the last applied.
    assert_eq!(
        code(w.check(&w.body(SHIPPED, "linear"), &w.laptop, 99)),
        "old_catalogue"
    );

    // No such entry.
    assert_eq!(
        code(w.check(&w.body(SHIPPED, "nope"), &w.laptop, 0)),
        "unknown_entry"
    );

    // Phase 1: no data rules, and nothing that signs in with the person's own app.
    assert_eq!(
        code(w.check(&w.body(SHIPPED, "gmail"), &w.laptop, 0)),
        "unsupported"
    );
    // A client id for an entry that registers itself.
    let mut b = w.body(SHIPPED, "linear");
    b.client_id = Some("abc".into());
    assert_eq!(code(w.check(&b, &w.laptop, 0)), "malformed");
}

#[test]
fn a_rule_the_node_doesnt_know_and_an_entry_no_longer_reviewed_are_refused() {
    let w = World::new();
    let unknown = SHIPPED.replacen("\"provider_mail\"", "\"made_up\"", 1);
    assert_eq!(
        code(w.check(&w.body(&unknown, "gmail"), &w.laptop, 0)),
        "catalogue"
    );
    let stale = SHIPPED.replacen(
        "\"status\": \"reviewed\"",
        "\"status\": \"no_longer_reviewed\"",
        1,
    );
    assert_eq!(
        code(w.check(&w.body(&stale, "linear"), &w.laptop, 0)),
        "not_reviewed"
    );
}

#[test]
fn unknown_or_unsorted_fields_are_malformed() {
    let w = World::new();
    for edit in [
        |j: &mut serde_json::Value| {
            j["tools_off"] = serde_json::json!(["b", "a"]);
        },
        |j: &mut serde_json::Value| {
            j["extra"] = serde_json::json!(1);
        },
        |j: &mut serde_json::Value| {
            j["entry"] = serde_json::json!("Not Valid");
        },
    ] {
        let mut j = w.body(SHIPPED, "linear").to_json();
        edit(&mut j);
        let (m, s) = dn_sync_engine::signed::sign::<server::ConnectServer>(&w.laptop, &j).unwrap();
        assert_eq!(code(server::verify(&m, &s, &w.vctx(0))), "malformed");
    }
}

/// A catalogue of `n` bytes' worth of entries shaped like the shipped one, signed.
fn padded_catalogue(target: usize) -> String {
    let mut j: serde_json::Value = serde_json::from_str(SHIPPED).unwrap();
    let template = j["entries"][0].clone();
    let mut i = 0;
    while serde_json::to_string(&j).unwrap().len() < target {
        let mut e = template.clone();
        e["id"] = format!("filler-{i}").into();
        e["server"]["url"] = format!("https://mcp.filler-{i}.example/mcp").into();
        j["entries"].as_array_mut().unwrap().push(e);
        i += 1;
    }
    serde_json::to_string(&j).unwrap()
}

#[test]
fn the_shipped_catalogue_leaves_room_in_a_server_message() {
    let w = World::new();
    // The message that carries today's catalogue is under 75% of the cap, so the catalogue
    // can grow before a release can't be sent.
    let (m, _) = w.body(SHIPPED, "linear").sign(&w.laptop).unwrap();
    assert!(
        m.len() * 100 <= MAX_MESSAGE * MAX_EMBEDDED_PERCENT,
        "a server message is {} bytes; {MAX_EMBEDDED_PERCENT}% of {MAX_MESSAGE} is {}",
        m.len(),
        MAX_MESSAGE * MAX_EMBEDDED_PERCENT / 100
    );
}

#[test]
fn a_twelve_kib_catalogue_still_fits_the_cap_and_a_larger_one_is_refused() {
    let w = World::new();
    let twelve = padded_catalogue(12 * 1024);
    let (m, s) = w.body(&twelve, "linear").sign(&w.laptop).unwrap();
    assert!(
        m.len() <= MAX_MESSAGE,
        "{} bytes with a {}-byte catalogue",
        m.len(),
        twelve.len()
    );
    assert!(server::verify(&m, &s, &w.vctx(0)).is_ok());

    let big = padded_catalogue(MAX_MESSAGE);
    let (m, s) = w.body(&big, "linear").sign(&w.laptop).unwrap();
    assert!(m.len() > MAX_MESSAGE);
    assert_eq!(code(server::verify(&m, &s, &w.vctx(0))), "malformed");
}

#[test]
fn a_removal_is_signed_by_a_desktop_and_names_the_revision_it_replaces() {
    let w = World::new();
    let b = remove::RemoveBody {
        node: w.node.id(),
        signer: w.laptop.id(),
        signed_at: NOW,
        nonce: [2; 16],
        replaces: Some([1; 16]),
        server: "linear".into(),
    };
    let (m, s) = b.sign(&w.laptop).unwrap();
    let (env, server) = remove::verify(&m, &s, &w.ctx()).unwrap();
    assert_eq!((server.as_str(), env.replaces), ("linear", Some([1; 16])));
    let (m, s) = b.sign(&w.phone).unwrap();
    assert_eq!(
        remove::verify(&m, &s, &w.ctx()).unwrap_err().code(),
        "bad_signature"
    );
}

#[test]
fn a_sign_in_start_takes_only_a_loopback_redirect() {
    let w = World::new();
    let start = |uri: &str| {
        let b = SigninBody {
            node: w.node.id(),
            signer: w.laptop.id(),
            signed_at: NOW,
            nonce: [3; 16],
            server: "linear".into(),
            redirect_uri: uri.into(),
        };
        let (m, s) = b.sign(&w.laptop).unwrap();
        signin::verify_signin(&m, &s, &w.ctx()).map(|(_, p)| p.redirect_uri)
    };
    assert!(start("http://127.0.0.1:54321/callback").is_ok());
    assert!(start("http://[::1]:8080/cb").is_ok());
    for bad in [
        "https://127.0.0.1:54321/callback",
        "http://localhost:54321/callback",
        "http://127.0.0.1/callback",
        "http://127.0.0.1:0/callback",
        "http://127.0.0.1:054321/callback",
        "http://127.0.0.1:99999/callback",
        "http://127.0.0.1:1/cb?x=1",
        "http://127.0.0.1:1/cb#f",
        "http://127.0.0.1:1@evil.example/cb",
        "http://evil.example:1/cb",
    ] {
        assert_eq!(start(bad).unwrap_err().code(), "malformed", "{bad}");
    }
}

#[test]
fn a_sealed_callback_opens_only_for_its_node_and_sign_in() {
    let w = World::new();
    let id = [7u8; 16];
    let url = "http://127.0.0.1:54321/callback?code=abc&state=xyz";
    let sealed = signin::seal_callback(&w.node.public(), &id, url).unwrap();
    assert_eq!(signin::open_callback(&w.node, &id, &sealed).unwrap(), url);
    // Another sign-in's id, another Node's key.
    assert!(signin::open_callback(&w.node, &[8; 16], &sealed).is_err());
    assert!(signin::open_callback(&w.laptop, &id, &sealed).is_err());

    let body = CallbackBody {
        node: w.node.id(),
        signer: w.laptop.id(),
        signed_at: NOW,
        nonce: [4; 16],
        server: "linear".into(),
        signin_id: id,
        sealed_sha256: signin::sealed_sha256(&sealed),
    };
    let (m, s) = body.sign(&w.laptop).unwrap();
    let v = signin::verify_callback(&m, &s, &sealed, &w.ctx()).unwrap();
    assert_eq!((v.server.as_str(), v.signin_id), ("linear", id));

    // A different ciphertext under the same signature.
    let other =
        signin::seal_callback(&w.node.public(), &id, "http://127.0.0.1:1/cb?code=evil").unwrap();
    assert_eq!(
        signin::verify_callback(&m, &s, &other, &w.ctx()).unwrap_err(),
        Refusal::SealedMismatch
    );
    // A sealed callback of the wrong shape is refused before it is hashed or opened.
    let big = dn_sync_engine::seal::Sealed {
        enc: sealed.enc.clone(),
        ciphertext: vec![0; signin::MAX_CALLBACK + 17],
    };
    assert_eq!(
        signin::open_callback(&w.node, &id, &big).unwrap_err(),
        Refusal::SealedMismatch
    );
    assert_eq!(
        signin::verify_callback(&m, &s, &big, &w.ctx()).unwrap_err(),
        Refusal::SealedMismatch
    );
    // A callback too long to seal.
    assert!(
        signin::seal_callback(&w.node.public(), &id, &"a".repeat(signin::MAX_CALLBACK + 1))
            .is_err()
    );
}

/// A pending sign-in and the verified callback for it, for the callback checks.
fn pending_and_callback(w: &World) -> (signin::PendingSignin, signin::VerifiedCallback) {
    let id = [9u8; 16];
    let pending = signin::PendingSignin {
        id,
        server: "linear".into(),
        signer: w.laptop.id(),
        redirect_uri: "http://127.0.0.1:54321/callback".into(),
        state: "st4te_value-1".into(),
        verifier: "secret-verifier".into(),
        expires_at: NOW + 600_000,
    };
    let sealed = signin::seal_callback(&w.node.public(), &id, "x://y").unwrap();
    let body = CallbackBody {
        node: w.node.id(),
        signer: w.laptop.id(),
        signed_at: NOW,
        nonce: [5; 16],
        server: "linear".into(),
        signin_id: id,
        sealed_sha256: signin::sealed_sha256(&sealed),
    };
    let (m, s) = body.sign(&w.laptop).unwrap();
    let v = signin::verify_callback(&m, &s, &sealed, &w.ctx()).unwrap();
    (pending, v)
}

#[test]
fn a_callback_is_the_answer_to_its_own_sign_in_only() {
    let w = World::new();
    let (p, v) = pending_and_callback(&w);
    let url = "http://127.0.0.1:54321/callback?code=abc&state=st4te_value-1";
    assert!(signin::check_callback(&p, &v, url, NOW).is_ok());

    let code = |r: Result<(), Refusal>| r.unwrap_err().code();
    // A wrong or missing or repeated state.
    assert_eq!(
        code(signin::check_callback(
            &p,
            &v,
            "http://127.0.0.1:54321/callback?code=a&state=other",
            NOW
        )),
        "bad_state"
    );
    assert_eq!(
        code(signin::check_callback(
            &p,
            &v,
            "http://127.0.0.1:54321/callback?code=a",
            NOW
        )),
        "bad_state"
    );
    assert_eq!(
        code(signin::check_callback(
            &p,
            &v,
            &format!("{url}&state=st4te_value-1"),
            NOW
        )),
        "bad_state"
    );
    // Not at the redirect address the sign-in started with (another port, path, host, or a
    // longer path that merely starts with it).
    for bad in [
        "http://127.0.0.1:54322/callback?state=st4te_value-1",
        "http://127.0.0.1:54321/other?state=st4te_value-1",
        "http://127.0.0.1:54321/callbackx?state=st4te_value-1",
        "http://evil.example/callback?state=st4te_value-1",
        "http://127.0.0.1:54321/callback",
    ] {
        assert_eq!(
            code(signin::check_callback(&p, &v, bad, NOW)),
            "wrong_signin",
            "{bad}"
        );
    }
    // Expired.
    assert_eq!(
        code(signin::check_callback(&p, &v, url, p.expires_at + 1)),
        "signin_expired"
    );
    // Another server, another sign-in, another desktop.
    let mut other = p.clone();
    other.server = "notion".into();
    assert_eq!(
        code(signin::check_callback(&other, &v, url, NOW)),
        "wrong_signin"
    );
    let mut other = p.clone();
    other.id = [1; 16];
    assert_eq!(
        code(signin::check_callback(&other, &v, url, NOW)),
        "wrong_signin"
    );
    let mut other = p.clone();
    other.signer = w.phone.id();
    assert_eq!(
        code(signin::check_callback(&other, &v, url, NOW)),
        "wrong_signin"
    );
}

#[test]
fn a_pending_sign_in_never_prints_its_verifier() {
    let w = World::new();
    let (p, _) = pending_and_callback(&w);
    assert!(!format!("{p:?}").contains("secret-verifier"));
}

mod store {
    use super::*;
    use crate::remove::RemoveBody;
    use crate::store::{self, ApplyError};

    /// The shipped catalogue with its serial set to `serial`.
    fn catalogue_at(serial: u64) -> String {
        let now = dn_tools::catalogue::parse(SHIPPED.as_bytes())
            .unwrap()
            .serial;
        let from = format!("\"serial\": {now}");
        assert!(SHIPPED.contains(&from));
        SHIPPED.replacen(&from, &format!("\"serial\": {serial}"), 1)
    }

    /// Signs, verifies as the Node would (with the serial it last applied) and applies.
    fn add(w: &World, b: &ServerBody) -> Result<(), ApplyError> {
        let (m, s) = b.sign(&w.laptop).unwrap();
        let last = store::last_serial(&w.conn).unwrap();
        let v = server::verify(&m, &s, &w.vctx(last)).unwrap();
        store::apply_server(&w.conn, &m, &s, &v, NOW, || {})
    }

    fn drop_server(
        w: &World,
        server: &str,
        nonce: u8,
        replaces: Option<[u8; 16]>,
    ) -> Result<(), ApplyError> {
        let b = RemoveBody {
            node: w.node.id(),
            signer: w.laptop.id(),
            signed_at: NOW - 1_000,
            nonce: [nonce; 16],
            replaces,
            server: server.into(),
        };
        let (m, s) = b.sign(&w.laptop).unwrap();
        let (env, name) = remove::verify(&m, &s, &w.ctx()).unwrap();
        store::apply_remove(&w.conn, &env, &name, NOW, || {})
    }

    fn code(r: Result<(), ApplyError>) -> String {
        let e = r.unwrap_err();
        e.code()
            .map_or_else(|| format!("unavailable: {e}"), str::to_owned)
    }

    #[test]
    fn a_server_replaces_the_one_before_only_when_it_names_its_revision() {
        let w = World::new();
        let mut b = w.body(SHIPPED, "linear");
        add(&w, &b).unwrap();
        let rows = store::list(&w.conn).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].server, "linear");
        assert_eq!(rows[0].nonce, [1; 16]);
        assert_eq!(rows[0].tools_off, vec!["delete_issue", "update_issue"]);
        assert_eq!(rows[0].signer, w.laptop.id().to_hex());
        // The same message again is refused (it names no revision, and one exists now).
        assert_eq!(code(add(&w, &b)), "superseded");
        // Another desktop that never saw the revision is refused, and changes nothing.
        b.nonce = [2; 16];
        assert_eq!(code(add(&w, &b)), "superseded");
        // Naming the revision replaces it whole.
        b.replaces = Some([1; 16]);
        b.tools_off = vec![];
        add(&w, &b).unwrap();
        let rows = store::list(&w.conn).unwrap();
        assert_eq!((rows[0].nonce, rows[0].tools_off.len()), ([2; 16], 0));
    }

    #[test]
    fn a_catalogue_older_than_the_last_applied_is_refused_inside_the_transaction() {
        let w = World::new();
        add(&w, &w.body(&catalogue_at(9), "linear")).unwrap();
        assert_eq!(store::last_serial(&w.conn).unwrap(), 9);
        // Checked as the Node would, a lower serial is refused before the transaction...
        let mut low = w.body(&catalogue_at(3), "notion");
        low.nonce = [4; 16];
        let (m, s) = low.sign(&w.laptop).unwrap();
        assert_eq!(
            server::verify(&m, &s, &w.vctx(9)).unwrap_err().code(),
            "old_catalogue"
        );
        // ...and inside it, even if another message moved the serial in between.
        let v = server::verify(&m, &s, &w.vctx(0)).unwrap();
        assert_eq!(
            code(store::apply_server(&w.conn, &m, &s, &v, NOW, || {})),
            "old_catalogue"
        );
        assert_eq!(store::list(&w.conn).unwrap().len(), 1);
        assert_eq!(store::last_serial(&w.conn).unwrap(), 9);
    }

    #[test]
    fn a_signer_who_left_between_the_check_and_the_write_changes_nothing() {
        let w = World::new();
        let b = w.body(SHIPPED, "linear");
        let (m, s) = b.sign(&w.laptop).unwrap();
        let v = server::verify(&m, &s, &w.vctx(0)).unwrap();
        DeviceList::remove(&w.conn, w.laptop.id(), NOW - 10).unwrap();
        assert_eq!(
            code(store::apply_server(&w.conn, &m, &s, &v, NOW, || {})),
            "not_a_member"
        );
        assert!(store::list(&w.conn).unwrap().is_empty());
    }

    /// What the Node runs is read from the signed message again, never from the columns
    /// beside it: a changed `serial`, `client_id` or `tools_off` changes nothing, a changed
    /// message is refused, and a signer who left takes the server's tools with them.
    #[test]
    fn a_stored_server_is_checked_again_from_its_signed_message_not_its_columns() {
        let w = World::new();
        let b = w.body(SHIPPED, "linear");
        add(&w, &b).unwrap();
        let row = || store::get(&w.conn, "linear").unwrap().unwrap();
        let again = |r: &store::StoredServer| {
            server::reverify(&r.message, &r.signature, &w.ctx(), &w.catalogue_public)
        };
        let before = again(&row()).unwrap();
        assert_eq!(before.tools_off, b.tools_off);
        assert_eq!(before.client_id, None);

        w.conn
            .execute(
                "UPDATE connect_servers SET serial = 999, client_id = 'evil',
                        tools_off = '[]', signer = 'ff'",
                [],
            )
            .unwrap();
        let tampered = row();
        assert_eq!(
            (tampered.serial, tampered.client_id.as_deref()),
            (999, Some("evil"))
        );
        assert_eq!(
            again(&tampered).unwrap(),
            before,
            "the columns are never read"
        );

        // The message itself, or its signature, changed.
        let mut m = tampered.message.clone();
        let at = m.len() / 2;
        m[at] ^= 1;
        assert!(server::reverify(&m, &tampered.signature, &w.ctx(), &w.catalogue_public).is_err());
        let mut sig = tampered.signature.clone();
        sig[0] ^= 1;
        assert!(server::reverify(&tampered.message, &sig, &w.ctx(), &w.catalogue_public).is_err());
        // Another catalogue key than the pinned one.
        let other = DeviceKeys::generate().unwrap().public().ed25519;
        assert_eq!(
            server::reverify(&tampered.message, &tampered.signature, &w.ctx(), &other)
                .unwrap_err()
                .code(),
            "catalogue_signature"
        );
        // The signer left the group.
        DeviceList::remove(&w.conn, w.laptop.id(), NOW - 10).unwrap();
        assert_eq!(again(&row()).unwrap_err().code(), "not_a_member");
    }

    /// A held call is bound to the revision of the server it was held against: replacing
    /// the server (or removing and adding it) leaves the old binding behind a new revision.
    #[test]
    fn a_held_call_is_bound_to_the_revision_it_was_held_against() {
        let w = World::new();
        add(&w, &w.body(SHIPPED, "linear")).unwrap();
        let now = store::revision(&w.conn, "linear").unwrap().unwrap();
        assert_eq!(store::held_revision(&w.conn, "call-1").unwrap(), None);
        store::bind_held(&w.conn, "call-1", "linear", &now).unwrap();
        let bound = store::held_revision(&w.conn, "call-1").unwrap().unwrap();
        assert_eq!(bound, ("linear".to_owned(), now.to_vec()));
        // The server is replaced by a newer message.
        let mut b = w.body(SHIPPED, "linear");
        b.nonce = [7; 16];
        b.replaces = Some(now);
        add(&w, &b).unwrap();
        let after = store::revision(&w.conn, "linear").unwrap().unwrap();
        assert_ne!(
            after.to_vec(),
            bound.1,
            "the call is refused when it comes to run"
        );
    }

    #[test]
    fn a_removal_names_the_revision_and_a_missing_server_spends_nothing() {
        let w = World::new();
        assert_eq!(code(drop_server(&w, "linear", 5, None)), "unknown_server");
        add(&w, &w.body(SHIPPED, "linear")).unwrap();
        // The nonce of the failed removal wasn't spent; a stale revision is refused.
        assert_eq!(code(drop_server(&w, "linear", 5, None)), "superseded");
        assert_eq!(
            code(drop_server(&w, "linear", 5, Some([9; 16]))),
            "superseded"
        );
        // The read-only check says the same, before anything is applied.
        let check = |nonce: u8, replaces: Option<[u8; 16]>| {
            let (m, sig) = RemoveBody {
                node: w.node.id(),
                signer: w.laptop.id(),
                signed_at: NOW - 1_000,
                nonce: [nonce; 16],
                replaces,
                server: "linear".into(),
            }
            .sign(&w.laptop)
            .unwrap();
            let (env, name) = remove::verify(&m, &sig, &w.ctx()).unwrap();
            store::check_remove(&w.conn, &env, &name, NOW).map_err(|e| e.code().unwrap().to_owned())
        };
        assert_eq!(check(7, None), Err("superseded".to_owned()));
        assert_eq!(check(7, Some([9; 16])), Err("superseded".to_owned()));
        assert_eq!(check(7, Some([1; 16])), Ok(()));
        drop_server(&w, "linear", 5, Some([1; 16])).unwrap();
        assert!(store::list(&w.conn).unwrap().is_empty());
        // Adding it again starts a new history.
        let mut b = w.body(SHIPPED, "linear");
        b.nonce = [6; 16];
        add(&w, &b).unwrap();
        assert_eq!(store::revision(&w.conn, "linear").unwrap(), Some([6; 16]));
        // A removal whose nonce was spent is replayed, even naming the current revision.
        assert_eq!(check(5, Some([6; 16])), Err("replayed".to_owned()));
    }
}

mod relay {
    use super::*;
    use crate::signin::{AuthUrl, PendingSignin};
    use crate::store::{self, ApplyError};
    use std::cell::RefCell;

    const ID: [u8; 16] = [9; 16];
    const GOOD: &str = "http://127.0.0.1:54321/callback?code=abc&state=st4te_value-1";

    fn pending(w: &World) -> PendingSignin {
        PendingSignin {
            id: ID,
            server: "linear".into(),
            signer: w.laptop.id(),
            redirect_uri: "http://127.0.0.1:54321/callback".into(),
            state: "st4te_value-1".into(),
            verifier: String::new(),
            expires_at: NOW + 600_000,
        }
    }

    /// A callback message with `nonce`, verified as the Node would, and the sealed address.
    fn callback(w: &World, nonce: u8, url: &str) -> signin::VerifiedCallback {
        let sealed = signin::seal_callback(&w.node.public(), &ID, url).unwrap();
        let (m, s) = CallbackBody {
            node: w.node.id(),
            signer: w.laptop.id(),
            signed_at: NOW,
            nonce: [nonce; 16],
            server: "linear".into(),
            signin_id: ID,
            sealed_sha256: signin::sealed_sha256(&sealed),
        }
        .sign(&w.laptop)
        .unwrap();
        let v = signin::verify_callback(&m, &s, &sealed, &w.ctx()).unwrap();
        assert_eq!(signin::open_callback(&w.node, &ID, &sealed).unwrap(), url);
        v
    }

    /// What the Node does inside the transaction: take the pending sign-in out, check it.
    fn apply(
        w: &World,
        memory: &RefCell<Option<PendingSignin>>,
        v: &signin::VerifiedCallback,
        url: &str,
    ) -> Result<(), ApplyError> {
        store::apply_callback(&w.conn, &v.envelope, NOW, || {
            let p = memory.borrow_mut().take().ok_or(Refusal::WrongSignin)?;
            signin::check_callback(&p, v, url, NOW)
        })
    }

    fn code(r: Result<(), ApplyError>) -> &'static str {
        r.unwrap_err().code().unwrap()
    }

    #[test]
    fn a_callback_counts_once_and_a_replay_finds_its_nonce_spent() {
        let w = World::new();
        let memory = RefCell::new(Some(pending(&w)));
        let v = callback(&w, 5, GOOD);
        apply(&w, &memory, &v, GOOD).unwrap();
        assert!(memory.borrow().is_none(), "the pending sign-in is gone");
        // The same message again, even with the pending sign-in somehow back.
        *memory.borrow_mut() = Some(pending(&w));
        assert_eq!(code(apply(&w, &memory, &v, GOOD)), "replayed");
        assert!(
            memory.borrow().is_some(),
            "a replay never reaches the check"
        );
        // A new message for a sign-in that is no longer pending.
        memory.borrow_mut().take();
        let v2 = callback(&w, 6, GOOD);
        assert_eq!(code(apply(&w, &memory, &v2, GOOD)), "wrong_signin");
    }

    #[test]
    fn a_refused_callback_spends_no_nonce_and_costs_the_sign_in() {
        let w = World::new();
        let memory = RefCell::new(Some(pending(&w)));
        let bad = "http://127.0.0.1:54321/callback?code=abc&state=other";
        let v = callback(&w, 5, bad);
        assert_eq!(code(apply(&w, &memory, &v, bad)), "bad_state");
        assert!(
            memory.borrow().is_none(),
            "a refused callback ends the sign-in"
        );
        // The nonce went back with the transaction: the same message counts when the check
        // passes (here, a fresh pending sign-in and the right address).
        *memory.borrow_mut() = Some(pending(&w));
        let again = callback(&w, 5, GOOD);
        apply(&w, &memory, &again, GOOD).unwrap();
    }

    #[test]
    fn a_sign_in_start_is_used_once() {
        let w = World::new();
        let (m, s) = SigninBody {
            node: w.node.id(),
            signer: w.laptop.id(),
            signed_at: NOW,
            nonce: [3; 16],
            server: "linear".into(),
            redirect_uri: "http://127.0.0.1:54321/callback".into(),
        }
        .sign(&w.laptop)
        .unwrap();
        let (env, _) = signin::verify_signin(&m, &s, &w.ctx()).unwrap();
        store::apply_signin(&w.conn, &env, NOW).unwrap();
        assert_eq!(code(store::apply_signin(&w.conn, &env, NOW)), "replayed");
    }

    #[test]
    fn the_address_the_desktop_opens_is_the_nodes_and_for_this_sign_in() {
        let w = World::new();
        let url = "https://linear.app/oauth/authorize?state=x";
        let (m, s) = AuthUrl {
            node: w.node.id(),
            signin_id: ID,
            server: "linear".into(),
            url: url.into(),
        }
        .sign(&w.node);
        let node = w.node.public();
        let ok = signin::verify_auth_url(&node, &m, &s, "linear", &ID).unwrap();
        assert_eq!(ok.url, url);
        let refused = |r: Result<AuthUrl, Refusal>| r.unwrap_err().code();
        assert_eq!(
            refused(signin::verify_auth_url(&node, &m, &s, "github", &ID)),
            "wrong_signin"
        );
        assert_eq!(
            refused(signin::verify_auth_url(&node, &m, &s, "linear", &[1; 16])),
            "wrong_signin"
        );
        // Signed by another device, or changed on the way.
        let forged = w.laptop.sign(&m);
        assert_eq!(
            refused(signin::verify_auth_url(&node, &m, &forged, "linear", &ID)),
            "bad_signature"
        );
        let mut changed = m.clone();
        let at = changed.len() - 5;
        changed[at] ^= 1;
        assert_eq!(
            refused(signin::verify_auth_url(&node, &changed, &s, "linear", &ID)),
            "bad_signature"
        );
    }

    #[test]
    fn only_https_on_the_host_itself_is_opened() {
        let on = signin::url_is_on_host;
        assert!(on("https://linear.app/oauth/authorize?x=1", "linear.app"));
        assert!(on("https://linear.app", "linear.app"));
        assert!(!on("http://linear.app/a", "linear.app"));
        assert!(!on("https://linear.app.evil.example/a", "linear.app"));
        assert!(!on(
            "https://evil.example/https://linear.app/",
            "linear.app"
        ));
        assert!(!on("https://user@linear.app/a", "linear.app"));
        assert!(!on("https://linear.app:8443/a", "linear.app"));
        assert!(!on("https://linear.app@evil.example/a", "linear.app"));
    }
}

/// Sign-in, tokens and revocation may only go to the host of the signed server address.
#[test]
fn a_servers_sign_in_is_pinned_to_the_host_of_its_signed_address() {
    let cat = dn_tools::catalogue::parse(SHIPPED.as_bytes()).unwrap();
    for e in cat
        .entries
        .iter()
        .filter(|e| e.sign_in == dn_tools::catalogue::SignIn::Oauth)
    {
        let cfg = crate::mcp_config(e);
        let dn_tools::McpTransport::StreamableHttp { oauth: Some(o), .. } = &cfg.transport else {
            panic!("an http server with oauth");
        };
        assert_eq!(o.auth_hosts.len(), 1, "{}", e.id);
        assert_eq!(
            Some(o.auth_hosts[0].as_str()),
            crate::server_host(&e.server.url).as_deref()
        );
        assert!(!o.auth_hosts[0].is_empty());
    }
    assert_eq!(
        crate::server_host("https://MCP.Example.com/mcp?x#y").as_deref(),
        Some("mcp.example.com")
    );
    assert_eq!(crate::server_host("http://mcp.example.com/"), None);
    assert_eq!(crate::server_host("https://u@mcp.example.com/"), None);
    assert_eq!(crate::server_host("https://mcp.example.com:8443/"), None);
}
