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

fn checked(w: &World, c: &SignedClaim, now: i64) -> std::result::Result<Claim, Refused> {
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
    assert_eq!(
        see(&w.conn, w.sc.chain(), &c, &read, NOW + 5).unwrap(),
        NOW + 5
    );
    assert_eq!(
        see(&w.conn, w.sc.chain(), &c, &read, NOW + DAY).unwrap(),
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
        claim(&w.dee.1, w.sc.chain(), &wait, Reason::Offline, NOW).unwrap(),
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
    see(&w.conn, w.sc.chain(), &c, &read, NOW).unwrap();
    let based = w.sc.chain().head_pos();
    w.sc.standby_stop(&w.steward, &c.hash()).unwrap();
    assert!(stopped(w.sc.chain(), &read));
    assert_eq!(
        checked(&w, &c, NOW),
        Err(Refused::Superseded {
            send_from: based + 1
        })
    );
    assert_eq!(settle(&w.conn, w.sc.chain(), NOW).unwrap(), 1);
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
    let read = read(&c.bytes).unwrap();
    see(&w.conn, w.sc.chain(), &c, &read, NOW).unwrap();
    assert_eq!(settle(&w.conn, w.sc.chain(), NOW + MAX_AGE_MS).unwrap(), 0);
    assert_eq!(
        settle(&w.conn, w.sc.chain(), NOW + MAX_AGE_MS + 1).unwrap(),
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
