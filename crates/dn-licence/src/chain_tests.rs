use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use serde_json::Value;

use super::chain::*;
use super::*;

const DAY: i64 = 86_400;
const T0: i64 = 1_795_000_000;

/// Keys made for these tests only; nothing is stored or printed.
struct Key(Ed25519KeyPair);

impl Key {
    fn new() -> Self {
        Self(Ed25519KeyPair::generate().unwrap())
    }
    fn raw(&self) -> [u8; 32] {
        self.0.public_key().as_ref().try_into().unwrap()
    }
    fn public(&self, id: &'static str) -> PublicKey {
        PublicKey {
            id,
            ed25519: self.raw(),
        }
    }
    fn sign(&self, bytes: &[u8]) -> Vec<u8> {
        self.0.sign(bytes).as_ref().to_vec()
    }
}

fn body(issuing: &Key) -> CertBody {
    CertBody {
        id: "svc-1".into(),
        ed25519: chain::to_hex(&issuing.raw()),
        not_before: T0,
        not_after: T0 + 90 * DAY,
        kinds: [(Kind::Trial, 14 * DAY), (Kind::Pro, 380 * DAY)].into(),
        may_withdraw: true,
    }
}

fn cert(root: &Key, body: &CertBody) -> String {
    write_cert(
        body,
        "root-1",
        &root.sign(&cert_signing_bytes(body).unwrap()),
    )
    .unwrap()
}

fn pro(issue_id: &str, issued_at: i64, days: i64) -> Payload {
    Payload {
        issue_id: issue_id.into(),
        licensee: "jo@example.com".into(),
        kind: Kind::Pro,
        entitlements: vec![NODE.into()],
        issued_at,
        expires_at: Some(issued_at + days * DAY),
    }
}

fn licence_file(issuing: &Key, cert: &str, payload: &Payload) -> String {
    let sig = issuing.sign(&signing_bytes(payload).unwrap());
    write_certified_file(payload, cert, &sig).unwrap()
}

struct Setup {
    root: Key,
    issuing: Key,
    cert: String,
}

fn setup() -> Setup {
    let root = Key::new();
    let issuing = Key::new();
    let cert = cert(&root, &body(&issuing));
    Setup {
        root,
        issuing,
        cert,
    }
}

impl Setup {
    fn roots(&self) -> [PublicKey; 1] {
        [self.root.public("root-1")]
    }
    fn file(&self, payload: &Payload) -> String {
        licence_file(&self.issuing, &self.cert, payload)
    }
}

#[test]
fn a_certified_licence_checks_out_and_names_its_issuing_key() {
    let s = setup();
    let p = pro("P-1", T0 + DAY, 379);
    let licence = verify(s.file(&p).as_bytes(), &s.roots()).unwrap();
    assert_eq!(licence.key, "svc-1");
    assert_eq!(licence.issuing_key.as_deref(), Some("svc-1"));
    assert_eq!(licence.payload, p);
    let value: Value = serde_json::from_str(&s.file(&p)).unwrap();
    assert_eq!(value["format"], 2);
}

#[test]
fn a_root_signed_licence_has_no_issuing_key() {
    let s = setup();
    let p = pro("P-1", T0, 30);
    let file = write_file(&p, "root-1", &s.root.sign(&signing_bytes(&p).unwrap())).unwrap();
    let licence = verify(file.as_bytes(), &s.roots()).unwrap();
    assert_eq!(licence.issuing_key, None);
}

#[test]
fn the_certificate_must_come_from_a_trusted_root_and_be_intact() {
    let s = setup();
    let file = s.file(&pro("P-1", T0, 30));
    let other = Key::new();
    assert_eq!(
        verify(file.as_bytes(), &[other.public("root-2")]),
        Err(LicenceError::UnknownKey("root-1".into()))
    );
    assert!(matches!(
        verify(file.as_bytes(), &[other.public("root-1")]),
        Err(LicenceError::Certificate(_))
    ));

    // A certificate with a longer life than the root signed.
    let mut value: Value = serde_json::from_str(&file).unwrap();
    value["cert"]["body"]["not_after"] = (T0 + 900 * DAY).into();
    assert!(matches!(
        verify(&serde_json::to_vec(&value).unwrap(), &s.roots()),
        Err(LicenceError::Certificate(_))
    ));

    // The envelope names another key than the certificate.
    let mut value: Value = serde_json::from_str(&file).unwrap();
    value["key"] = "svc-2".into();
    assert!(matches!(
        verify(&serde_json::to_vec(&value).unwrap(), &s.roots()),
        Err(LicenceError::Certificate(_))
    ));
}

#[test]
fn a_licence_signed_by_another_key_than_the_certified_one_is_refused() {
    let s = setup();
    let intruder = Key::new();
    let file = licence_file(&intruder, &s.cert, &pro("P-1", T0, 30));
    assert_eq!(
        verify(file.as_bytes(), &s.roots()),
        Err(LicenceError::Signature)
    );
}

#[test]
fn formats_and_certificates_must_go_together() {
    let s = setup();
    let file = s.file(&pro("P-1", T0, 30));
    let mut value: Value = serde_json::from_str(&file).unwrap();
    value["format"] = 1.into();
    assert!(matches!(
        verify(&serde_json::to_vec(&value).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
    value["format"] = 2.into();
    value.as_object_mut().unwrap().remove("cert");
    assert!(matches!(
        verify(&serde_json::to_vec(&value).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
}

#[test]
fn the_issuing_key_signs_only_what_its_certificate_allows() {
    let s = setup();
    let roots = s.roots();
    let refused = |p: &Payload| verify(s.file(p).as_bytes(), &roots);

    // Before and after the certificate's dates (back-dating stays inside them).
    assert!(matches!(
        refused(&pro("P-1", T0 - 1, 30)),
        Err(LicenceError::NotCovered(_))
    ));
    assert!(matches!(
        refused(&pro("P-1", T0 + 90 * DAY + 1, 30)),
        Err(LicenceError::NotCovered(_))
    ));
    assert!(verify(s.file(&pro("P-1", T0 + 90 * DAY, 30)).as_bytes(), &roots).is_ok());

    // Longer than the cap, and a licence without an end.
    assert!(matches!(
        refused(&pro("P-1", T0, 381)),
        Err(LicenceError::NotCovered(_))
    ));
    let mut forever = pro("P-1", T0, 30);
    forever.expires_at = None;
    assert!(matches!(
        refused(&forever),
        Err(LicenceError::NotCovered(_))
    ));

    // A trial longer than 14 days, and a kind the certificate doesn't list.
    let mut trial = pro("T-1", T0, 15);
    trial.kind = Kind::Trial;
    assert!(matches!(refused(&trial), Err(LicenceError::NotCovered(_))));
    let mut alpha = pro("A-1", T0, 30);
    alpha.kind = Kind::Alpha;
    assert!(matches!(refused(&alpha), Err(LicenceError::NotCovered(_))));
}

#[test]
fn a_certificate_can_t_promise_more_than_an_issuing_key_may_have() {
    let issuing = Key::new();
    let mut b = body(&issuing);
    b.not_after = b.not_before + 91 * DAY;
    assert!(matches!(
        cert_signing_bytes(&b),
        Err(LicenceError::Certificate(_))
    ));
    let mut b = body(&issuing);
    b.kinds.insert(Kind::Founding, DAY);
    assert!(matches!(
        cert_signing_bytes(&b),
        Err(LicenceError::Certificate(_))
    ));
    let mut b = body(&issuing);
    b.kinds.insert(Kind::Trial, 15 * DAY);
    assert!(matches!(
        cert_signing_bytes(&b),
        Err(LicenceError::Certificate(_))
    ));
    let mut b = body(&issuing);
    b.kinds.clear();
    b.may_withdraw = false;
    assert!(matches!(
        cert_signing_bytes(&b),
        Err(LicenceError::Certificate(_))
    ));
}

fn withdrawal(s: &Setup, ids: &[&str]) -> (Value, WithdrawalBody, Vec<u8>) {
    let body = WithdrawalBody {
        key: "svc-1".into(),
        withdrawn: ids.iter().map(|i| (*i).to_owned()).collect(),
        issued_at: T0 + 10 * DAY,
    };
    let sig = s.issuing.sign(&withdrawal_signing_bytes(&body).unwrap());
    (serde_json::from_str(&s.cert).unwrap(), body, sig)
}

fn revocation(root: &Key, keys: &[&str]) -> (String, RevocationBody, Vec<u8>) {
    let body = RevocationBody {
        revoked_keys: keys.iter().map(|k| (*k).to_owned()).collect(),
        issued_at: T0 + 20 * DAY,
    };
    let sig = root.sign(&revocation_signing_bytes(&body).unwrap());
    ("root-1".into(), body, sig)
}

#[test]
fn a_withdrawn_licence_is_refused_and_others_still_work() {
    let s = setup();
    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-1"])]).unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    let gone = verify(s.file(&pro("P-1", T0, 30)).as_bytes(), &s.roots()).unwrap();
    let kept = verify(s.file(&pro("P-2", T0, 30)).as_bytes(), &s.roots()).unwrap();
    assert_eq!(list.check(&gone), Err(LicenceError::Withdrawn));
    assert_eq!(list.check(&kept), Ok(()));
    assert!(LicenceError::Withdrawn.to_string().contains("withdrawn"));
}

#[test]
fn an_issuing_key_withdraws_only_its_own_licences() {
    let s = setup();
    // Another issuing key, certified by the same root, signs a licence with the same id.
    let other = Key::new();
    let mut b = body(&other);
    b.id = "svc-2".into();
    let other_cert = cert(&s.root, &b);
    let theirs = licence_file(&other, &other_cert, &pro("P-1", T0, 30));
    let theirs = verify(theirs.as_bytes(), &s.roots()).unwrap();

    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-1"])]).unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    assert_eq!(list.check(&theirs), Ok(()));

    // A withdrawal body that names another key than its signer is refused.
    let (cert, mut wbody, _) = withdrawal(&s, &["P-1"]);
    wbody.key = "svc-2".into();
    let sig = s.issuing.sign(&withdrawal_signing_bytes(&wbody).unwrap());
    let bad = Withdrawals::write(&[], &[(cert, wbody, sig)]).unwrap();
    assert!(Withdrawals::read(&bad, &s.roots()).is_err());
}

#[test]
fn a_key_that_may_not_withdraw_can_t() {
    let root = Key::new();
    let issuing = Key::new();
    let mut b = body(&issuing);
    b.may_withdraw = false;
    let s = Setup {
        cert: cert(&root, &b),
        root,
        issuing,
    };
    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-1"])]).unwrap();
    assert!(Withdrawals::read(&list, &s.roots()).is_err());
}

#[test]
fn only_a_root_revokes_a_key_and_then_all_its_licences_are_refused() {
    let s = setup();
    let licence = verify(s.file(&pro("P-9", T0, 30)).as_bytes(), &s.roots()).unwrap();

    let list = Withdrawals::write(&[revocation(&s.root, &["svc-1"])], &[]).unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    assert_eq!(list.check(&licence), Err(LicenceError::Withdrawn));

    // Signed by the issuing key instead of the root: refused whole.
    let forged = Withdrawals::write(&[revocation(&s.issuing, &["svc-1"])], &[]).unwrap();
    assert!(Withdrawals::read(&forged, &s.roots()).is_err());
}

#[test]
fn a_licence_signed_by_a_root_can_t_be_withdrawn_by_a_list() {
    let s = setup();
    let p = pro("P-1", T0, 30);
    let file = write_file(&p, "root-1", &s.root.sign(&signing_bytes(&p).unwrap())).unwrap();
    let licence = verify(file.as_bytes(), &s.roots()).unwrap();
    let list = Withdrawals::write(
        &[revocation(&s.root, &["root-1"])],
        &[withdrawal(&s, &["P-1"])],
    )
    .unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    assert_eq!(list.check(&licence), Ok(()));
}

#[test]
fn merging_an_older_or_partial_list_undoes_nothing() {
    let s = setup();
    let roots = s.roots();
    let full = Withdrawals::write(
        &[revocation(&s.root, &["svc-9"])],
        &[withdrawal(&s, &["P-1"])],
    )
    .unwrap();
    let full = Withdrawals::read(&full, &roots).unwrap();
    let older = Withdrawals::read(&Withdrawals::write(&[], &[]).unwrap(), &roots).unwrap();

    let merged = full.merge(&older, &roots, T0 + 30 * DAY).unwrap();
    let gone = verify(s.file(&pro("P-1", T0, 30)).as_bytes(), &roots).unwrap();
    assert_eq!(merged.check(&gone), Err(LicenceError::Withdrawn));

    // Stored and read back, it says the same.
    let again = Withdrawals::read(&merged.to_bytes().unwrap(), &roots).unwrap();
    assert_eq!(again.check(&gone), Err(LicenceError::Withdrawn));

    // Merging the same list twice keeps one copy of each entry.
    let twice = merged.merge(&full, &roots, T0 + 30 * DAY).unwrap();
    assert_eq!(twice.to_bytes().unwrap(), merged.to_bytes().unwrap());
}

#[test]
fn a_withdrawal_is_dropped_only_after_every_licence_it_could_name_has_ended() {
    let s = setup();
    let roots = s.roots();
    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-1"])]).unwrap();
    let list = Withdrawals::read(&list, &roots).unwrap();
    let end = T0 + 90 * DAY + MAX_PRO_SECS;
    let gone = verify(s.file(&pro("P-1", T0, 30)).as_bytes(), &roots).unwrap();

    let kept = Withdrawals::empty().merge(&list, &roots, end).unwrap();
    assert_eq!(kept.check(&gone), Err(LicenceError::Withdrawn));
    let dropped = Withdrawals::empty().merge(&list, &roots, end + 1).unwrap();
    assert_eq!(dropped.check(&gone), Ok(()));
}

#[test]
fn a_withdrawal_by_a_revoked_key_is_ignored_and_dropped_on_merge() {
    let s = setup();
    let roots = s.roots();
    let list = Withdrawals::write(
        &[revocation(&s.root, &["svc-1"])],
        &[withdrawal(&s, &["P-1"])],
    )
    .unwrap();
    let list = Withdrawals::read(&list, &roots).unwrap();
    let merged = Withdrawals::empty().merge(&list, &roots, T0).unwrap();
    let stored: Value = serde_json::from_slice(&merged.to_bytes().unwrap()).unwrap();
    assert_eq!(stored["withdrawals"].as_array().unwrap().len(), 0);
    assert_eq!(stored["revocations"].as_array().unwrap().len(), 1);
}

#[test]
fn verify_with_applies_the_list() {
    let s = setup();
    let file = s.file(&pro("P-1", T0, 30));
    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-1"])]).unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    assert_eq!(
        verify_with(file.as_bytes(), &s.roots(), &list),
        Err(LicenceError::Withdrawn)
    );
    assert!(verify_with(file.as_bytes(), &s.roots(), &Withdrawals::empty()).is_ok());
}

#[test]
fn every_part_refuses_unknown_fields_and_bad_entries() {
    let s = setup();
    let roots = s.roots();
    // A certificate body with a field the root didn't mean.
    let file = s.file(&pro("P-1", T0, 30));
    let mut value: Value = serde_json::from_str(&file).unwrap();
    value["cert"]["body"]["extra"] = true.into();
    assert!(matches!(
        verify(&serde_json::to_vec(&value).unwrap(), &roots),
        Err(LicenceError::Certificate(_))
    ));
    // A certified file built from text that isn't a certificate.
    let p = pro("P-1", T0, 30);
    let sig = s.issuing.sign(&signing_bytes(&p).unwrap());
    assert!(matches!(
        write_certified_file(&p, "not json", &sig),
        Err(LicenceError::Certificate(_))
    ));
    assert!(matches!(
        write_certified_file(&p, "{}", &sig),
        Err(LicenceError::Certificate(_))
    ));
    // A revocation from an unknown root, and one that names no key.
    let stranger = Key::new();
    let (_, body, sig) = revocation(&stranger, &["svc-1"]);
    let list = Withdrawals::write(&[("root-2".into(), body, sig)], &[]).unwrap();
    assert!(Withdrawals::read(&list, &roots).is_err());
    let list = Withdrawals::write(&[revocation(&s.root, &[])], &[]).unwrap();
    assert!(Withdrawals::read(&list, &roots).is_err());
    // An unknown field inside an entry.
    let list = Withdrawals::write(&[revocation(&s.root, &["svc-9"])], &[]).unwrap();
    let mut value: Value = serde_json::from_slice(&list).unwrap();
    value["revocations"][0]["extra"] = 1.into();
    assert!(Withdrawals::read(&serde_json::to_vec(&value).unwrap(), &roots).is_err());
    // A withdrawal made outside its key's dates.
    let (cert, mut wbody, _) = withdrawal(&s, &["P-1"]);
    wbody.issued_at = T0 + 91 * DAY;
    let sig = s.issuing.sign(&withdrawal_signing_bytes(&wbody).unwrap());
    let list = Withdrawals::write(&[], &[(cert, wbody, sig)]).unwrap();
    assert!(Withdrawals::read(&list, &roots).is_err());
}

#[test]
fn a_merge_that_would_grow_past_the_cap_is_refused() {
    let s = setup();
    let roots = s.roots();
    let big = |n: i64| {
        let ids: Vec<String> = (0..9_000).map(|i| format!("P-{n}-{i:08}")).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let (cert, mut body, _) = withdrawal(&s, &ids);
        body.issued_at += n;
        let sig = s.issuing.sign(&withdrawal_signing_bytes(&body).unwrap());
        let bytes = Withdrawals::write(&[], &[(cert, body, sig)]).unwrap();
        Withdrawals::read(&bytes, &roots).unwrap()
    };
    let a = big(1);
    let b = big(2);
    assert_eq!(a.merge(&b, &roots, T0), Err(ListError("too large".into())));
}

#[test]
fn a_list_that_is_too_large_or_damaged_is_refused() {
    let s = setup();
    assert!(Withdrawals::read(&vec![b' '; MAX_LIST_BYTES + 1], &s.roots()).is_err());
    assert!(Withdrawals::read(b"{\"format\":2}", &s.roots()).is_err());
    assert!(Withdrawals::read(b"{\"format\":1,\"extra\":1}", &s.roots()).is_err());
    assert!(Withdrawals::read(b"{\"format\":1}", &s.roots()).is_ok());
}

#[test]
fn the_labels_differ_so_no_signature_passes_as_another_kind() {
    let labels = [
        SIGNING_LABEL,
        BOUND_SIGNING_LABEL,
        CERT_LABEL,
        WITHDRAW_LABEL,
        REVOKE_LABEL,
    ];
    for (i, a) in labels.iter().enumerate() {
        for b in &labels[i + 1..] {
            assert_ne!(a, b);
            assert!(!a.starts_with(b) && !b.starts_with(a));
        }
    }
    assert!(REVOKED_KEYS.is_empty());
}

// --- Format 3: bound to a Node ---

const NODE_KEY: &str = "d67d9f0671ee0857f342c01200934c044546fffc9981ca28072b7769423cf523";

fn binding() -> Binding {
    Binding {
        node: NODE_KEY.into(),
        max_computers: 2,
        max_phones: 1,
    }
}

impl Setup {
    fn bound_file(&self, payload: &Payload, binding: &Binding) -> String {
        let sig = self
            .issuing
            .sign(&bound_signing_bytes(payload, binding).unwrap());
        write_bound_file(payload, binding, &self.cert, &sig).unwrap()
    }
}

#[test]
fn a_bound_licence_checks_out_and_works_only_on_its_own_node() {
    let s = setup();
    let p = pro("P-1", T0 + DAY, 35);
    let file = s.bound_file(&p, &binding());
    let value: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(value["format"], FORMAT_BOUND);
    let licence = verify(file.as_bytes(), &s.roots()).unwrap();
    assert_eq!(licence.payload, p);
    assert_eq!(licence.binding, Some(binding()));
    assert_eq!(licence.check_node(NODE_KEY), Ok(()));
    assert_eq!(licence.check_node(&NODE_KEY.to_uppercase()), Ok(()));
    let other = "0".repeat(64);
    assert_eq!(licence.check_node(&other), Err(LicenceError::OtherNode));
    assert!(
        LicenceError::OtherNode
            .to_string()
            .contains("belongs to another Node")
    );
}

#[test]
fn an_unbound_licence_names_no_node() {
    let s = setup();
    let licence = verify(s.file(&pro("P-1", T0, 30)).as_bytes(), &s.roots()).unwrap();
    assert_eq!(licence.binding, None);
    assert_eq!(licence.check_node(NODE_KEY), Ok(()));
}

#[test]
fn the_binding_is_signed_with_the_payload() {
    let s = setup();
    let file = s.bound_file(&pro("P-1", T0, 35), &binding());
    let base: Value = serde_json::from_str(&file).unwrap();
    for (path, new) in [
        ("max_computers", Value::from(3)),
        ("max_phones", Value::from(5)),
        ("node", Value::from("0".repeat(64))),
    ] {
        let mut v = base.clone();
        v["binding"][path] = new;
        assert_eq!(
            verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
            Err(LicenceError::Signature),
            "{path}"
        );
    }
    let mut v = base.clone();
    v["payload"]["licensee"] = "someone@example.com".into();
    assert_eq!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Signature)
    );
}

#[test]
fn an_unbound_signature_can_t_be_passed_off_as_bound() {
    // A format 2 file plus a binding added afterwards: the payload-only signature doesn't
    // cover the binding, and the labels differ, so it fails.
    let s = setup();
    let mut v: Value = serde_json::from_str(&s.file(&pro("P-1", T0, 35))).unwrap();
    v["format"] = FORMAT_BOUND.into();
    v["binding"] = serde_json::to_value(binding()).unwrap();
    assert_eq!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Signature)
    );
}

#[test]
fn formats_and_bindings_must_go_together() {
    let s = setup();
    let bound: Value =
        serde_json::from_str(&s.bound_file(&pro("P-1", T0, 35), &binding())).unwrap();
    let mut v = bound.clone();
    v.as_object_mut().unwrap().remove("binding");
    assert!(matches!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
    let mut v = bound.clone();
    v["format"] = FORMAT_CERTIFIED.into();
    assert!(matches!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
    let mut v = bound.clone();
    v.as_object_mut().unwrap().remove("cert");
    assert!(matches!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
    let mut v = bound.clone();
    v["binding"]["extra"] = 1.into();
    assert!(matches!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Signature | LicenceError::Damaged(_))
    ));
    let mut v = bound;
    v["format"] = 4.into();
    assert_eq!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::NewerFormat(4))
    );
}

#[test]
fn a_binding_must_name_a_node_key_and_sane_limits_and_the_licence_must_end() {
    let p = pro("P-1", T0, 35);
    let bad = [
        Binding {
            node: NODE_KEY.to_uppercase(),
            ..binding()
        },
        Binding {
            node: NODE_KEY[..62].into(),
            ..binding()
        },
        Binding {
            node: format!("{}zz", &NODE_KEY[..62]),
            ..binding()
        },
        Binding {
            max_computers: 0,
            ..binding()
        },
        Binding {
            max_computers: MAX_DEVICES + 1,
            ..binding()
        },
        Binding {
            max_phones: MAX_DEVICES + 1,
            ..binding()
        },
    ];
    for b in bad {
        assert!(
            matches!(bound_signing_bytes(&p, &b), Err(LicenceError::Damaged(_))),
            "{b:?}"
        );
    }
    let open_ended = Payload {
        expires_at: None,
        ..p
    };
    assert!(matches!(
        bound_signing_bytes(&open_ended, &binding()),
        Err(LicenceError::Damaged(_))
    ));
    assert!(
        bound_signing_bytes(
            &pro("P-1", T0, 35),
            &Binding {
                max_phones: 0,
                ..binding()
            }
        )
        .is_ok()
    );
}

#[test]
fn a_bound_licence_still_obeys_the_certificate_and_withdrawals() {
    let s = setup();
    // Longer than the certificate allows for `pro`.
    let too_long = pro("P-1", T0, 381);
    let sig = s
        .issuing
        .sign(&bound_signing_bytes(&too_long, &binding()).unwrap());
    let file = write_bound_file(&too_long, &binding(), &s.cert, &sig).unwrap();
    assert!(matches!(
        verify(file.as_bytes(), &s.roots()),
        Err(LicenceError::NotCovered(_))
    ));
    let file = s.bound_file(&pro("P-2", T0 + DAY, 35), &binding());
    let list = Withdrawals::write(&[], &[withdrawal(&s, &["P-2"])]).unwrap();
    let list = Withdrawals::read(&list, &s.roots()).unwrap();
    assert_eq!(
        verify_with(file.as_bytes(), &s.roots(), &list),
        Err(LicenceError::Withdrawn)
    );
}

#[test]
fn a_null_binding_is_refused_in_every_format() {
    let s = setup();
    for file in [
        s.file(&pro("P-1", T0, 30)),
        s.bound_file(&pro("P-1", T0, 35), &binding()),
    ] {
        let mut v: Value = serde_json::from_str(&file).unwrap();
        v["binding"] = Value::Null;
        assert!(matches!(
            verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
            Err(LicenceError::Damaged(_))
        ));
    }
}

#[test]
fn the_limits_hold_at_their_edges_and_numbers_must_be_whole() {
    let s = setup();
    let p = pro("P-1", T0, 35);
    let widest = Binding {
        max_computers: MAX_DEVICES,
        max_phones: MAX_DEVICES,
        ..binding()
    };
    let licence = verify(s.bound_file(&p, &widest).as_bytes(), &s.roots()).unwrap();
    assert_eq!(licence.binding, Some(widest));
    let single = Binding {
        max_computers: 1,
        max_phones: 0,
        ..binding()
    };
    assert!(verify(s.bound_file(&p, &single).as_bytes(), &s.roots()).is_ok());
    // A float or a negative number fails the signature or the parse, never reads as a limit.
    let base: Value = serde_json::from_str(&s.bound_file(&p, &binding())).unwrap();
    for bad in [Value::from(2.0), Value::from(-1)] {
        let mut v = base.clone();
        v["binding"]["max_computers"] = bad;
        assert!(verify(&serde_json::to_vec(&v).unwrap(), &s.roots()).is_err());
    }
}

#[test]
fn a_bound_licence_needs_a_certificate_and_a_whole_signature() {
    let s = setup();
    let p = pro("P-1", T0, 35);
    // Signed by the root itself, without a certificate.
    let sig = s.root.sign(&bound_signing_bytes(&p, &binding()).unwrap());
    let mut v: Value =
        serde_json::from_str(&write_bound_file(&p, &binding(), &s.cert, &sig).unwrap()).unwrap();
    v.as_object_mut().unwrap().remove("cert");
    v["key"] = "root-1".into();
    assert!(matches!(
        verify(&serde_json::to_vec(&v).unwrap(), &s.roots()),
        Err(LicenceError::Damaged(_))
    ));
    assert_eq!(
        write_bound_file(&p, &binding(), &s.cert, &[0u8; 63]),
        Err(LicenceError::Signature)
    );
}
