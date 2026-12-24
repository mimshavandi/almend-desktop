use super::*;
use crate::change::GroupId;
use crate::devices::DeviceKind;
use crate::identity::PublicIdentity;
use crate::space::chain::standby_statement;
use crate::space::{MemberId, Role, StewardChain};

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
    claim(
        &w.ben.1,
        w.sc.chain(),
        &waiting(w, at),
        Reason::Offline,
        at,
        &BTreeSet::new(),
    )
    .unwrap()
    .unwrap()
}

fn checked(w: &World, c: &SignedClaim, now: i64) -> std::result::Result<CheckedClaim, Refused> {
    check(w.sc.chain(), c, now, &BTreeSet::new()).unwrap()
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
        claim_notice("Ben's desktop", "Ana's laptop", "a new key"),
        "Ben's desktop will take over as steward unless Ana's laptop comes online. Waiting: a new key."
    );
}

#[test]
fn only_the_named_standby_claims() {
    let mut w = world();
    let wait = waiting(&w, NOW);
    // Another owner can't, nor can the standby once the designation is void.
    assert_eq!(
        claim(
            &w.dee.1,
            w.sc.chain(),
            &wait,
            Reason::Offline,
            NOW,
            &BTreeSet::new()
        )
        .unwrap(),
        Err(Refused::NotTheStandby)
    );
    let c = claimed(&w, NOW);
    // A device that accepted an urgent removal against the standby refuses it.
    let marked = BTreeSet::from([w.ben.1.id()]);
    assert_eq!(
        check(w.sc.chain(), &c, NOW, &marked).unwrap(),
        Err(Refused::NotTheStandby)
    );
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
            NOW,
            &BTreeSet::new()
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
            claim(&w.ben.1, chain, r, Reason::Offline, NOW, &BTreeSet::new()).unwrap(),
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
    let c = claim(
        &w.ben.1,
        w.sc.chain(),
        &wait,
        Reason::Offline,
        NOW,
        &BTreeSet::new(),
    )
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
        claim(
            &w.ben.1,
            w.sc.chain(),
            &wait,
            Reason::Offline,
            NOW,
            &BTreeSet::new()
        )
        .unwrap(),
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
    w.sc.checkpoint(&w.steward, &crate::change::Vector::default(), &[0; 32])
        .unwrap();
    let c = claimed(&w, NOW);
    assert_eq!(
        check(&behind, &c, NOW, &BTreeSet::new()).unwrap(),
        Err(Refused::Behind)
    );
    // The same position with another entry.
    let mut other = StewardChain::from_parts(behind, &w.steward, clock).unwrap();
    other.standby_stop(&w.steward, &[1; 32]).unwrap();
    assert_eq!(
        check(other.chain(), &c, NOW, &BTreeSet::new()).unwrap(),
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
    assert_eq!(
        copy_to(chain, NOW, NOW + HOUR_MS - 1, &BTreeSet::new()),
        None
    );
    let (to, mb) = copy_to(chain, NOW, NOW + HOUR_MS, &BTreeSet::new()).unwrap();
    assert_eq!(to, w.ben.1.id());
    assert_eq!(mb, chain.device(to).unwrap().mailbox);
    assert_eq!(
        named_notice("Ben's desktop"),
        "Ben's desktop is the backup owner"
    );
    assert!(none_notice("Ana's laptop").starts_with("Membership changes stop while Ana's laptop"));
}

#[test]
fn a_marked_standby_gets_no_copies_and_makes_no_claim() {
    let w = world();
    let chain = w.sc.chain();
    let marked = BTreeSet::from([w.ben.1.id()]);
    assert_eq!(copy_to(chain, NOW, NOW + HOUR_MS, &marked), None);
    assert_eq!(
        claim(
            &w.ben.1,
            chain,
            &waiting(&w, NOW),
            Reason::Offline,
            NOW,
            &marked
        )
        .unwrap(),
        Err(Refused::NotTheStandby)
    );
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
        claim(
            &w.ben.1,
            w.sc.chain(),
            &first,
            Reason::Offline,
            NOW,
            &BTreeSet::new()
        )
        .unwrap(),
        Err(Refused::Waiting(_))
    ));
}

#[test]
fn a_cleared_or_marked_former_standby_is_told_nothing_about_the_chain() {
    let mut w = world();
    let c = claimed(&w, NOW);
    let behind = w.sc.chain().clone();
    // Marked here: refused before the chain is looked at, even on a chain it is ahead of.
    let marked = BTreeSet::from([w.ben.1.id()]);
    w.sc.checkpoint(&w.steward, &crate::change::Vector::default(), &[0; 32])
        .unwrap();
    let ahead = claimed(&w, NOW);
    assert_eq!(
        check(&behind, &ahead, NOW, &marked).unwrap(),
        Err(Refused::NotTheStandby)
    );
    assert_eq!(
        check(w.sc.chain(), &c, NOW, &marked).unwrap(),
        Err(Refused::NotTheStandby)
    );
    // Unmarked, the standby that stands is sent the entries after its claim.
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
