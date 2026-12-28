// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::chain::standby_statement;
use crate::space::{MemberId, Role, StewardChain};
use dn_sync::change::GroupId;
use dn_sync::devices::DeviceKind;
use dn_sync::identity::PublicIdentity;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 24 * HOUR_MS;

fn clock() -> i64 {
    NOW
}

fn mailbox(d: &PublicIdentity) -> Mailbox {
    Mailbox::new("https://relay.example", d).unwrap()
}

struct World {
    steward: DeviceKeys,
    sc: StewardChain,
    /// The backup owner's member and desktop.
    ben: (MemberId, DeviceKeys),
    /// An owner and an editor.
    dee: (MemberId, DeviceKeys),
    cy: (MemberId, DeviceKeys),
    conn: rusqlite::Connection,
}

fn member(sc: &mut StewardChain, steward: &DeviceKeys, role: Role) -> (MemberId, DeviceKeys) {
    let (m, _) = sc.add_member(steward, "Ben", role, None).unwrap();
    let d = DeviceKeys::generate().unwrap();
    sc.add_device(
        steward,
        &d.public(),
        DeviceKind::Desktop,
        m,
        mailbox(&d.public()),
        None,
    )
    .unwrap();
    (m, d)
}

fn world() -> World {
    let steward = DeviceKeys::generate().unwrap();
    let mut sc = StewardChain::create(
        &steward,
        GroupId::random().unwrap(),
        DeviceKind::Desktop,
        mailbox(&steward.public()),
        "Ana",
        clock,
    )
    .unwrap();
    let ben = member(&mut sc, &steward, Role::Owner);
    let dee = member(&mut sc, &steward, Role::Owner);
    let cy = member(&mut sc, &steward, Role::Editor);
    let st = standby_statement(
        &ben.1,
        &sc.chain().space(),
        &steward.public(),
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    sc.set_standby(&steward, Some((ben.1.id(), st)), None)
        .unwrap();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(MIGRATION).unwrap();
    World {
        steward,
        sc,
        ben,
        dee,
        cy,
        conn,
    }
}

/// A request from Dee that waits: an owner asking for a new key.
fn waiting(w: &World, signed_at: i64) -> SignedRequest {
    request::sign(
        &w.dee.1,
        &w.sc.chain().space(),
        Ask::Rotate {},
        None,
        signed_at,
        signed_at + DAY,
    )
    .unwrap()
}

fn claimed(w: &World, at: i64) -> SignedClaim {
    claim(&w.ben.1, w.sc.chain(), &waiting(w, at), Reason::Offline, at)
        .unwrap()
        .unwrap()
}

fn checked(w: &World, c: &SignedClaim, now: i64) -> std::result::Result<CheckedClaim, Refused> {
    check(w.sc.chain(), c, Some(&co(&w.dee.1, c, now)), now).unwrap()
}

/// `by`'s co-signature of `c`, signed at `at` or, if later, at the claim's `signed_at`, made
/// with no checks: what any device could send. For a claim that can't be read, it names
/// nothing.
fn co(by: &DeviceKeys, c: &SignedClaim, at: i64) -> SignedCosign {
    let (space, term, based_on, standby, at) = match read(&c.bytes) {
        Ok(x) => (x.space, 0, x.based_on, x.signer, at.max(x.signed_at)),
        Err(_) => (GroupId([0; 16]), 0, ([0; 32], 0), DeviceId([0; 16]), at),
    };
    forged_cosign(
        by,
        CosignWire {
            space: b64::encode(&space.0),
            signer: by.id().to_hex(),
            signed_at: at,
            nonce: "00".repeat(16),
            term,
            based_on: BasedOnWire {
                hash: b64::encode(&based_on.0),
                pos: based_on.1,
            },
            standby: standby.to_hex(),
            claim: b64::encode(&c.hash()),
        },
    )
}

fn forged_cosign(by: &DeviceKeys, w: CosignWire) -> SignedCosign {
    let mut bytes = COSIGN_PREFIX.to_vec();
    bytes.extend(canonical_json(&serde_json::to_value(&w).unwrap()).unwrap());
    SignedCosign {
        signature: by.sign(&bytes),
        bytes,
    }
}

#[test]
fn the_standby_claims_and_every_device_records_its_first_sight() {
    let w = world();
    let c = claimed(&w, NOW);
    let read = checked(&w, &c, NOW).unwrap();
    assert_eq!(read.signer, w.ben.1.id());
    assert_eq!(read.old_steward, w.steward.id());
    assert_eq!(
        read.based_on,
        (w.sc.chain().head(), w.sc.chain().head_pos())
    );
    assert_eq!(read.reason, Reason::Offline);
    assert_eq!(
        Some(read.standby_entry),
        w.sc.chain().standby().map(|s| s.1)
    );
    // First sight is this device's clock, kept from the first time.
    assert_eq!(see(&w.conn, w.sc.chain(), &read, NOW + 5).unwrap(), NOW + 5);
    assert_eq!(
        see(&w.conn, w.sc.chain(), &read, NOW + DAY).unwrap(),
        NOW + 5
    );
    assert_eq!(
        first_seen(&w.conn, &w.sc.chain().space(), &c.hash()).unwrap(),
        Some(NOW + 5)
    );
    assert_eq!(
        claim_notice(
            "Ben's desktop",
            "Ana's laptop",
            "a new key",
            Reason::Offline
        ),
        "Ben's desktop will take over as steward unless Ana's laptop comes online. Waiting: a new key."
    );
    assert_eq!(
        claim_notice("Ben's desktop", "Ana's laptop", "a new key", Reason::Lost),
        "Ben's desktop says Ana's laptop is lost and will take over as steward. Waiting: a new key."
    );
}

#[test]
fn only_the_named_standby_claims() {
    let mut w = world();
    let wait = waiting(&w, NOW);
    // Another owner can't, nor can the standby once the designation is void.
    assert_eq!(
        claim(&w.dee.1, w.sc.chain(), &wait, Reason::Offline, NOW).unwrap(),
        Err(Refused::NotTheStandby)
    );
    let c = claimed(&w, NOW);
    // Demoted, the standby's claim is refused; a claim of its own after that too.
    w.sc.set_role(
        &w.steward,
        w.ben.0,
        Role::Editor,
        &[(w.ben.1.id(), 0)],
        None,
    )
    .unwrap();
    assert!(checked(&w, &c, NOW).is_err());
    assert_eq!(
        claim(
            &w.ben.1,
            w.sc.chain(),
            &waiting(&w, NOW),
            Reason::Offline,
            NOW
        )
        .unwrap(),
        Err(Refused::NotTheStandby)
    );
}

#[test]
fn a_claim_rests_on_a_real_waiting_request() {
    let w = world();
    let chain = w.sc.chain();
    let refused = |r: &SignedRequest| {
        matches!(
            claim(&w.ben.1, chain, r, Reason::Offline, NOW).unwrap(),
            Err(Refused::Waiting(_))
        )
    };
    // An editor asking for a new key: not a request its signer may make.
    let editor = request::sign(
        &w.cy.1,
        &chain.space(),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(refused(&editor));
    // Expired at the claim's time.
    let old = request::sign(
        &w.dee.1,
        &chain.space(),
        Ask::Rotate {},
        None,
        NOW - 2 * DAY,
        NOW - DAY,
    )
    .unwrap();
    assert!(refused(&old));
    // A forged signature.
    let mut forged = waiting(&w, NOW);
    forged.signature[0] ^= 1;
    assert!(refused(&forged));
    // Naming the backup owner can't start a takeover.
    let st = standby_statement(
        &w.dee.1,
        &chain.space(),
        &w.steward.public(),
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let name = Ask::SetStandby {
        standby: Some(w.dee.1.id().to_hex()),
        statement: Some(st),
    };
    let ana = request::sign(&w.steward, &chain.space(), name, None, NOW, NOW + DAY).unwrap();
    assert!(refused(&ana));
}

#[test]
fn an_answered_request_can_no_longer_carry_a_claim() {
    let mut w = world();
    let wait = waiting(&w, NOW);
    let c = claim(&w.ben.1, w.sc.chain(), &wait, Reason::Offline, NOW)
        .unwrap()
        .unwrap();
    // The steward answers it: the chain moved, so the claim is superseded.
    let ok = request::check(w.sc.chain(), &wait, NOW, |_, _| Ok(request::Seen::New))
        .unwrap()
        .unwrap();
    w.sc.rotate(&w.steward, Some(ok.answer)).unwrap();
    let before = w.sc.chain().head_pos();
    assert_eq!(
        checked(&w, &c, NOW),
        Err(Refused::Superseded { send_from: before })
    );
    assert!(matches!(
        claim(&w.ben.1, w.sc.chain(), &wait, Reason::Offline, NOW).unwrap(),
        Err(Refused::Waiting(_))
    ));
}

#[test]
fn the_steward_stops_a_claim_with_any_entry_after_it() {
    let mut w = world();
    let c = claimed(&w, NOW);
    let read = checked(&w, &c, NOW).unwrap();
    see(&w.conn, w.sc.chain(), &read, NOW).unwrap();
    let based = w.sc.chain().head_pos();
    w.sc.standby_stop(&w.steward, &c.hash()).unwrap();
    assert!(stopped(w.sc.chain(), &read));
    assert_eq!(
        checked(&w, &c, NOW),
        Err(Refused::Superseded {
            send_from: based + 1
        })
    );
    // Kept until no device can follow it, since a takeover on it can still win a race.
    assert_eq!(settle(&w.conn, w.sc.chain(), NOW).unwrap(), 0);
    assert_eq!(
        settle(&w.conn, w.sc.chain(), NOW + MAX_AGE_MS + WAIT_MS + 1).unwrap(),
        1
    );
}

#[test]
fn a_claim_is_dated_within_bounds() {
    let w = world();
    let c = claimed(&w, NOW);
    // Five minutes ahead at most.
    assert!(checked(&w, &c, NOW - AHEAD_MS).is_ok());
    assert_eq!(
        checked(&w, &c, NOW - AHEAD_MS - 1),
        Err(Refused::FromTheFuture)
    );
    // Seven days old at most, and then forgotten.
    assert!(checked(&w, &c, NOW + MAX_AGE_MS).is_ok());
    assert_eq!(checked(&w, &c, NOW + MAX_AGE_MS + 1), Err(Refused::Expired));
    let read = checked(&w, &c, NOW).unwrap();
    see(&w.conn, w.sc.chain(), &read, NOW).unwrap();
    assert_eq!(
        settle(&w.conn, w.sc.chain(), NOW + MAX_AGE_MS + WAIT_MS).unwrap(),
        0
    );
    assert_eq!(
        settle(&w.conn, w.sc.chain(), NOW + MAX_AGE_MS + WAIT_MS + 1).unwrap(),
        1
    );
    // A claim dated well before it arrived is shown as such.
    assert_eq!(dated_back_hours(NOW, NOW + 10 * MINUTE_MS), None);
    assert_eq!(dated_back_hours(NOW, NOW + 5 * HOUR_MS + 1), Some(5));
    assert_eq!(
        dated_back_notice("Ben's desktop", 5),
        "Ben's desktop dated its claim 5 hours before this device received it."
    );
}

#[test]
fn a_claim_on_a_chain_this_device_doesnt_hold_yet_or_another_branch() {
    let mut w = world();
    let behind = w.sc.chain().clone();
    w.sc.checkpoint(&w.steward, &dn_sync::change::Vector::default(), &[0; 32])
        .unwrap();
    let c = claimed(&w, NOW);
    assert_eq!(
        check(&behind, &c, Some(&co(&w.dee.1, &c, NOW)), NOW).unwrap(),
        Err(Refused::Behind)
    );
    // The same position with another entry.
    let mut other = StewardChain::from_parts(behind, &w.steward, clock).unwrap();
    other.standby_stop(&w.steward, &[1; 32]).unwrap();
    assert_eq!(
        check(other.chain(), &c, Some(&co(&w.dee.1, &c, NOW)), NOW).unwrap(),
        Err(Refused::OtherBranch)
    );
}

#[test]
fn a_tampered_or_foreign_claim_is_refused() {
    let w = world();
    let mut c = claimed(&w, NOW);
    c.signature[0] ^= 1;
    assert!(matches!(checked(&w, &c, NOW), Err(Refused::Malformed(_))));
    let mut c = claimed(&w, NOW);
    c.bytes.push(b' ');
    assert!(matches!(checked(&w, &c, NOW), Err(Refused::Malformed(_))));
}

#[test]
fn an_unanswered_request_is_copied_to_the_standby_after_an_hour() {
    let w = world();
    let chain = w.sc.chain();
    assert_eq!(copy_to(chain, NOW, NOW + HOUR_MS - 1), None);
    let (to, mb) = copy_to(chain, NOW, NOW + HOUR_MS).unwrap();
    assert_eq!(to, w.ben.1.id());
    assert_eq!(mb, chain.device(to).unwrap().mailbox);
    assert_eq!(
        named_notice("Ben's desktop"),
        "Ben's desktop is the backup owner"
    );
    assert!(none_notice("Ana's laptop").starts_with("Membership changes stop while Ana's laptop"));
}

/// Signs `w` as `by` with the fields given, for claims no honest standby makes.
fn forged(by: &DeviceKeys, w: ClaimWire) -> SignedClaim {
    let mut bytes = CLAIM_PREFIX.to_vec();
    bytes.extend(canonical_json(&serde_json::to_value(&w).unwrap()).unwrap());
    SignedClaim {
        signature: by.sign(&bytes),
        bytes,
    }
}

fn wire(w: &World, by: &DeviceKeys, chain: &Chain, wait: &SignedRequest) -> ClaimWire {
    ClaimWire {
        space: b64::encode(&chain.space().0),
        signer: by.id().to_hex(),
        signed_at: NOW,
        nonce: hex(&[1; 16]),
        standby_entry: b64::encode(&chain.standby().map_or([0; 32], |s| s.1)),
        based_on: BasedOnWire {
            hash: b64::encode(&chain.head()),
            pos: chain.head_pos(),
        },
        old_steward: w.steward.id().to_hex(),
        waiting: SignedMessage {
            bytes: b64::encode(&wait.bytes),
            signature: b64::encode(&wait.signature),
        },
        reason: Reason::Lost,
    }
}

#[test]
fn a_stale_claim_from_a_device_never_named_gets_no_entries() {
    let mut w = world();
    let old = w.sc.chain().clone();
    let c = forged(&w.cy.1, wire(&w, &w.cy.1, &old, &waiting(&w, NOW)));
    w.sc.standby_stop(&w.steward, &[1; 32]).unwrap();
    assert_eq!(checked(&w, &c, NOW), Err(Refused::NotTheStandby));
    // Nor from a removed device, whatever its claim.
    w.sc.remove_device(&w.steward, w.cy.1.id(), w.steward.id(), 0, None)
        .unwrap();
    assert_eq!(checked(&w, &c, NOW), Err(Refused::NotTheStandby));
}

#[test]
fn every_field_of_a_claim_is_checked() {
    let w = world();
    let chain = w.sc.chain();
    let wait = waiting(&w, NOW);
    let base = || wire(&w, &w.ben.1, chain, &wait);
    // As made, it passes.
    assert!(checked(&w, &forged(&w.ben.1, base()), NOW).is_ok());
    let mut c = base();
    c.old_steward = w.dee.1.id().to_hex();
    assert!(matches!(
        checked(&w, &forged(&w.ben.1, c), NOW),
        Err(Refused::Malformed(_))
    ));
    let mut c = base();
    c.standby_entry = b64::encode(&[9; 32]);
    assert_eq!(
        checked(&w, &forged(&w.ben.1, c), NOW),
        Err(Refused::NotTheStandby)
    );
    let mut c = base();
    c.space = b64::encode(&[7; 16]);
    assert!(matches!(
        checked(&w, &forged(&w.ben.1, c), NOW),
        Err(Refused::Malformed(_))
    ));
    // A waiting request of another space, or by a device since removed.
    let elsewhere = request::sign(
        &w.dee.1,
        &GroupId([7; 16]),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let c = wire(&w, &w.ben.1, chain, &elsewhere);
    assert!(matches!(
        checked(&w, &forged(&w.ben.1, c), NOW),
        Err(Refused::Waiting(_))
    ));
    // Too large.
    let mut big = forged(&w.ben.1, base());
    big.bytes.resize(MAX_CLAIM + 1, b' ');
    assert!(matches!(checked(&w, &big, NOW), Err(Refused::Malformed(_))));
}

#[test]
fn a_void_designation_stops_a_claim_already_made() {
    let void = |f: &dyn Fn(&mut World)| {
        let mut w = world();
        let c = claimed(&w, NOW);
        f(&mut w);
        // The chain moved, so the claim no longer rests on the head either way; a fresh one
        // on the new head is refused as not the standby.
        assert!(checked(&w, &c, NOW).is_err());
        let wait = waiting(&w, NOW);
        let fresh = forged(&w.ben.1, wire(&w, &w.ben.1, w.sc.chain(), &wait));
        assert_eq!(checked(&w, &fresh, NOW), Err(Refused::NotTheStandby));
    };
    void(&|w| {
        w.sc.remove_member(
            &w.steward,
            w.ben.0,
            w.steward.id(),
            &[(w.ben.1.id(), 0)],
            None,
        )
        .unwrap();
    });
    void(&|w| {
        w.sc.set_role(
            &w.steward,
            w.ben.0,
            Role::Editor,
            &[(w.ben.1.id(), 0)],
            None,
        )
        .unwrap();
    });
    void(&|w| {
        w.sc.set_standby(&w.steward, None, None).unwrap();
    });
}

#[test]
fn a_superseded_waiting_request_carries_no_claim() {
    let mut w = world();
    // Dee asked to make Cy a viewer, then replaced that with a request the steward applied.
    let chain = w.sc.chain().clone();
    let first = request::sign(
        &w.dee.1,
        &chain.space(),
        Ask::SetRole {
            member: w.cy.0.to_hex(),
            role: Role::Viewer,
        },
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let second = request::sign(
        &w.dee.1,
        &chain.space(),
        Ask::SetRole {
            member: w.cy.0.to_hex(),
            role: Role::Commenter,
        },
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let ok = request::check(&chain, &second, NOW, |_, _| Ok(request::Seen::New))
        .unwrap()
        .unwrap();
    w.sc.set_role(
        &w.steward,
        w.cy.0,
        Role::Commenter,
        &[(w.cy.1.id(), 0)],
        Some(ok.answer),
    )
    .unwrap();
    assert!(matches!(
        claim(&w.ben.1, w.sc.chain(), &first, Reason::Offline, NOW).unwrap(),
        Err(Refused::Waiting(_))
    ));
}

#[test]
fn a_cleared_former_standby_is_told_nothing_about_the_chain() {
    let mut w = world();
    let c = claimed(&w, NOW);
    w.sc.checkpoint(&w.steward, &dn_sync::change::Vector::default(), &[0; 32])
        .unwrap();
    // The standby that stands is sent the entries after its claim.
    assert!(matches!(
        checked(&w, &c, NOW),
        Err(Refused::Superseded { .. })
    ));
    // Cleared: no more.
    w.sc.set_standby(&w.steward, None, None).unwrap();
    assert_eq!(checked(&w, &c, NOW), Err(Refused::NotTheStandby));
}

#[test]
fn a_device_keeps_one_claim_per_standby_and_term() {
    let w = world();
    let first = claimed(&w, NOW);
    let second = claimed(&w, NOW + 1);
    let space = w.sc.chain().space();
    let a = checked(&w, &first, NOW).unwrap();
    assert_eq!(see(&w.conn, w.sc.chain(), &a, NOW).unwrap(), NOW);
    // The second replaces the first, and its wait starts when it is seen.
    let b = checked(&w, &second, NOW + HOUR_MS).unwrap();
    assert_eq!(
        see(&w.conn, w.sc.chain(), &b, NOW + HOUR_MS).unwrap(),
        NOW + HOUR_MS
    );
    assert_eq!(first_seen(&w.conn, &space, &first.hash()).unwrap(), None);
    // The first, sent again, replaces it in turn: only ever a later start.
    assert_eq!(
        see(&w.conn, w.sc.chain(), &a, NOW + 2 * HOUR_MS).unwrap(),
        NOW + 2 * HOUR_MS
    );
    assert_eq!(first_seen(&w.conn, &space, &second.hash()).unwrap(), None);
}

#[test]
fn a_third_owner_co_signs_and_only_one() {
    let mut w = world();
    let c = claimed(&w, NOW);
    let chain = w.sc.chain().clone();
    assert!(needs_cosign(&chain));
    // Without a co-signature, refused: not co-signing is how an owner objects.
    assert!(matches!(
        check(&chain, &c, None, NOW).unwrap(),
        Err(Refused::Cosign(_))
    ));
    // Dee, the third owner, co-signs it.
    let by_dee = cosign(&w.dee.1, &chain, &c, NOW).unwrap().unwrap();
    let ok = check(&chain, &c, Some(&by_dee), NOW).unwrap().unwrap();
    assert_eq!(ok.cosign(), Some(&by_dee));
    // The steward's person, the standby's, and an editor can't.
    let ana_phone = DeviceKeys::generate().unwrap();
    let ana = chain.device(w.steward.id()).unwrap().member;
    w.sc.add_device(
        &w.steward,
        &ana_phone.public(),
        DeviceKind::Phone,
        ana,
        mailbox(&ana_phone.public()),
        None,
    )
    .unwrap();
    let chain = w.sc.chain().clone();
    let c = claimed(&w, NOW);
    for by in [&w.steward, &ana_phone, &w.ben.1, &w.cy.1] {
        assert!(matches!(
            cosign(by, &chain, &c, NOW).unwrap(),
            Err(Refused::Cosign(_))
        ));
        assert!(matches!(
            check(&chain, &c, Some(&co(by, &c, NOW)), NOW).unwrap(),
            Err(Refused::Cosign(_))
        ));
    }
    // Dee demoted: no third owner, so none is needed, and none is accepted.
    w.sc.set_role(
        &w.steward,
        w.dee.0,
        Role::Editor,
        &[(w.dee.1.id(), 0)],
        None,
    )
    .unwrap();
    let chain = w.sc.chain().clone();
    let own = request::sign(
        &w.ben.1,
        &chain.space(),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let c = claim(&w.ben.1, &chain, &own, Reason::Offline, NOW)
        .unwrap()
        .unwrap();
    assert!(!needs_cosign(&chain));
    assert!(check(&chain, &c, None, NOW).unwrap().is_ok());
    assert!(matches!(
        check(&chain, &c, Some(&co(&w.dee.1, &c, NOW)), NOW).unwrap(),
        Err(Refused::Cosign(_))
    ));
}

#[test]
fn a_co_signature_names_this_claim_and_is_dated_within_bounds() {
    let w = world();
    let chain = w.sc.chain();
    let c = claimed(&w, NOW);
    let other = claimed(&w, NOW);
    let good = || {
        let x = read(&c.bytes).unwrap();
        CosignWire {
            space: b64::encode(&x.space.0),
            signer: w.dee.1.id().to_hex(),
            signed_at: NOW,
            nonce: "00".repeat(16),
            term: 0,
            based_on: BasedOnWire {
                hash: b64::encode(&x.based_on.0),
                pos: x.based_on.1,
            },
            standby: x.signer.to_hex(),
            claim: b64::encode(&c.hash()),
        }
    };
    let take = |cs: SignedCosign, now| check(chain, &c, Some(&cs), now).unwrap();
    assert!(take(forged_cosign(&w.dee.1, good()), NOW).is_ok());
    let bad = [
        CosignWire {
            claim: b64::encode(&other.hash()),
            ..good()
        },
        CosignWire { term: 1, ..good() },
        CosignWire {
            space: b64::encode(&[9; 16]),
            ..good()
        },
        CosignWire {
            based_on: BasedOnWire {
                hash: b64::encode(&[9; 32]),
                pos: 0,
            },
            ..good()
        },
        CosignWire {
            standby: w.dee.1.id().to_hex(),
            ..good()
        },
        CosignWire {
            signer: w.cy.1.id().to_hex(),
            ..good()
        },
        // Before the claim.
        CosignWire {
            signed_at: NOW - 1,
            ..good()
        },
    ];
    for wire in bad {
        assert!(matches!(
            take(forged_cosign(&w.dee.1, wire), NOW),
            Err(Refused::Cosign(_))
        ));
    }
    // Signed by another key than the device it names.
    assert!(matches!(
        take(forged_cosign(&w.cy.1, good()), NOW),
        Err(Refused::Cosign(_))
    ));
    // More than 5 minutes ahead of this device's clock.
    let ahead = CosignWire {
        signed_at: NOW + AHEAD_MS + 1,
        ..good()
    };
    assert!(matches!(
        take(forged_cosign(&w.dee.1, ahead), NOW),
        Err(Refused::Cosign(_))
    ));
    let ahead = CosignWire {
        signed_at: NOW + AHEAD_MS,
        ..good()
    };
    assert!(take(forged_cosign(&w.dee.1, ahead), NOW).is_ok());
    // Junk.
    let junk = SignedCosign {
        bytes: b"junk".to_vec(),
        signature: [0; 64],
    };
    assert!(matches!(take(junk, NOW), Err(Refused::Cosign(_))));
}

#[test]
fn a_co_signer_never_vouches_for_a_back_dated_or_refused_claim() {
    let w = world();
    let chain = w.sc.chain();
    let c = claimed(&w, NOW);
    assert!(cosign(&w.dee.1, chain, &c, NOW + AHEAD_MS).unwrap().is_ok());
    assert!(matches!(
        cosign(&w.dee.1, chain, &c, NOW + AHEAD_MS + 1).unwrap(),
        Err(Refused::Cosign(_))
    ));
    // Nor for one dated after its own clock, even within 5 minutes.
    assert!(matches!(
        cosign(&w.dee.1, chain, &c, NOW - 1).unwrap(),
        Err(Refused::Cosign(_))
    ));
    assert!(cosign(&w.dee.1, chain, &c, NOW).unwrap().is_ok());
    // A claim every device would refuse: tampered.
    let mut bent = c.clone();
    bent.signature[0] ^= 1;
    assert!(cosign(&w.dee.1, chain, &bent, NOW).unwrap().is_err());
    // What it signs reads back as this claim.
    let cs = cosign(&w.dee.1, chain, &c, NOW).unwrap().unwrap();
    let r = read_cosign(&cs.bytes).unwrap();
    assert_eq!(r.claim, c.hash());
    assert_eq!(r.standby, w.ben.1.id());
    assert_eq!(r.signer, w.dee.1.id());
    assert_eq!(r.term, chain.term());
}
