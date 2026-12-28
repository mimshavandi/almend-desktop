// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::chain::{StewardChain, keys_in, standby_statement};
use crate::space::change::{Opened, SpaceChange, open, seal};
use crate::space::request::{self, Ask};
use crate::space::standby::{Reason, WAIT_MS, claim};
use crate::space::verdict::{Verdict, judge};
use crate::space::{Mailbox, marks, removal};
use dn_sync::change::{Change, GroupId, Op, Vector};
use dn_sync::devices::DeviceKind;
use dn_sync::envelope::GroupKey;
use dn_sync::hlc::Hlc;
use dn_sync::identity::{DeviceKeys, PublicIdentity};

const NOW: i64 = 1_800_000_000_000;
const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

fn clock() -> i64 {
    NOW
}
fn at_1h() -> i64 {
    NOW + HOUR
}
fn at_26h() -> i64 {
    NOW + 26 * HOUR
}
/// When a device that first saw the claim at `TAKEN` follows: an old-steward entry signed
/// then counts as signed after the takeover there.
fn after_wait() -> i64 {
    TAKEN + WAIT_MS
}
/// When the takeover counts as signed on a device that first saw its claim at `TAKEN`.
fn t_time_here() -> i64 {
    TAKEN + WAIT_MS - standby::AHEAD_MS
}

/// When the standby takes over in these tests.
const TAKEN: i64 = NOW + 25 * HOUR;

fn mailbox(d: &PublicIdentity) -> Mailbox {
    Mailbox::new("https://relay.example", d).unwrap()
}

fn fresh_mailbox() -> Mailbox {
    mailbox(&DeviceKeys::generate().unwrap().public())
}

/// Ana's desktop is the steward; Ben's desktop the backup owner; Dee an owner; Cy an editor.
/// `based` is the chain the claim rests on.
struct World {
    ana: DeviceKeys,
    ben: (MemberId, DeviceKeys),
    dee: (MemberId, DeviceKeys),
    cy: (MemberId, DeviceKeys),
    based: Chain,
    claim: SignedClaim,
    /// Dee's co-signature of the claim, if Dee is the third owner.
    cosign: Option<SignedCosign>,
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

fn world_with(reason: Reason) -> World {
    world_full(reason, true)
}

/// A space where Dee is an editor: no third owner, so no co-signature.
fn two_owners() -> World {
    world_full(Reason::Offline, false)
}

/// [`two_owners`], with `reason`.
fn two_owners_with(reason: Reason) -> World {
    world_full(reason, false)
}

fn world_full(reason: Reason, third_owner: bool) -> World {
    let ana = DeviceKeys::generate().unwrap();
    let mut sc = StewardChain::create(
        &ana,
        GroupId::random().unwrap(),
        DeviceKind::Desktop,
        mailbox(&ana.public()),
        "Ana",
        clock,
    )
    .unwrap();
    sc.set_request_mailbox(&ana, fresh_mailbox()).unwrap();
    let ben = member(&mut sc, &ana, Role::Owner);
    let dee = member(
        &mut sc,
        &ana,
        if third_owner {
            Role::Owner
        } else {
            Role::Editor
        },
    );
    let cy = member(&mut sc, &ana, Role::Editor);
    let st = standby_statement(
        &ben.1,
        &sc.chain().space(),
        &ana.public(),
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    sc.set_standby(&ana, Some((ben.1.id(), st)), None).unwrap();
    let based = sc.chain().clone();
    let waiting =
        request::sign(&ben.1, &based.space(), Ask::Rotate {}, None, NOW, NOW + DAY).unwrap();
    let claim = claim(&ben.1, &based, &waiting, reason, NOW)
        .unwrap()
        .unwrap();
    let cosign = third_owner.then(|| {
        standby::cosign(&dee.1, &based, &claim, NOW)
            .unwrap()
            .unwrap()
    });
    World {
        ana,
        ben,
        dee,
        cy,
        based,
        claim,
        cosign,
    }
}

fn world() -> World {
    world_with(Reason::Offline)
}

fn conn() -> rusqlite::Connection {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    for m in [
        crate::space::MIGRATION,
        MIGRATION,
        standby::MIGRATION,
        marks::MIGRATION,
        removal::MIGRATION,
    ] {
        c.execute_batch(m).unwrap();
    }
    c
}

/// The standby's takeover, signed at `TAKEN`.
fn takeover(w: &World) -> (StewardChain, Entry) {
    StewardChain::take_over(
        w.based.clone(),
        &w.ben.1,
        &w.claim,
        w.cosign.as_ref(),
        fresh_mailbox(),
        TAKEN,
        clock,
    )
    .unwrap()
}

/// The old steward, back at `when`, writes `f` on the chain the claim rests on.
fn old_steward(w: &World, when: fn() -> i64, f: impl FnOnce(&mut StewardChain)) -> StewardChain {
    let mut sc = StewardChain::from_parts(w.based.clone(), &w.ana, when).unwrap();
    f(&mut sc);
    sc
}

/// The old steward's first entry after `based_on`.
fn first_after(w: &World, sc: &StewardChain) -> Entry {
    sc.chain().entries()[w.based.entries().len()].clone()
}

/// A device that follows: it first sees the takeover at `TAKEN`, so it follows 24 hours
/// later.
fn followed(c: &rusqlite::Connection, chain: &mut Chain, t: &Entry) -> Followed {
    assert_eq!(
        follow(c, chain, t.clone(), TAKEN).unwrap(),
        Followed::At(TAKEN + WAIT_MS)
    );
    follow(c, chain, t.clone(), TAKEN + WAIT_MS).unwrap()
}

#[test]
fn claim_wait_takeover_follow() {
    let w = world();
    let c = conn();
    let mut device = w.based.clone();
    // The device sees the claim two hours after it was signed.
    let read = standby::check(&device, &w.claim, w.cosign.as_ref(), NOW + 2 * HOUR)
        .unwrap()
        .unwrap();
    standby::see(&c, &device, &read, NOW + 2 * HOUR).unwrap();
    // The standby can't take over before its own 24 hours.
    assert!(
        StewardChain::take_over(
            w.based.clone(),
            &w.ben.1,
            &w.claim,
            w.cosign.as_ref(),
            fresh_mailbox(),
            NOW + WAIT_MS - 1,
            clock
        )
        .is_err()
    );
    let (sc, t) = takeover(&w);
    assert_eq!(sc.chain().steward(), w.ben.1.id());
    // The device follows 24 hours after its own first sight, not the claim's date.
    assert_eq!(
        follow(&c, &mut device, t.clone(), TAKEN).unwrap(),
        Followed::At(NOW + 26 * HOUR)
    );
    assert_eq!(device.head_pos(), w.based.head_pos());
    assert_eq!(
        follow(&c, &mut device, t.clone(), NOW + 26 * HOUR).unwrap(),
        Followed::Now { voided: vec![] }
    );
    assert_eq!(device.steward(), w.ben.1.id());
    assert_eq!(device.term(), 1);
    assert_eq!(device.standby(), None);
    assert_ne!(device.request_mailbox(), w.based.request_mailbox());
    // Followed again, nothing changes.
    assert_eq!(
        follow(&c, &mut device, t, NOW + 27 * HOUR).unwrap(),
        Followed::Now { voided: vec![] }
    );
    // The old steward stays a member, an owner: reason `offline`.
    assert!(device.device(w.ana.id()).unwrap().removed.is_none());
    assert_eq!(
        following_notice("Ben's desktop", "10:00"),
        "Ben's desktop took over as steward. This device follows at 10:00."
    );
}

#[test]
fn a_back_dated_claim_makes_no_device_follow_before_its_own_24_hours() {
    let w = world();
    let c = conn();
    let mut device = w.based.clone();
    let (_, t) = takeover(&w);
    // First seen together with the takeover, a day after the claim's date.
    let late = NOW + 2 * DAY;
    assert_eq!(
        follow(&c, &mut device, t.clone(), late).unwrap(),
        Followed::At(late + WAIT_MS)
    );
    assert_eq!(
        follow(&c, &mut device, t.clone(), late + WAIT_MS - 1).unwrap(),
        Followed::At(late + WAIT_MS)
    );
    assert_eq!(device.steward(), w.ana.id());
    assert!(matches!(
        follow(&c, &mut device, t, late + WAIT_MS).unwrap(),
        Followed::Now { .. }
    ));
}

#[test]
fn a_takeover_dated_ahead_of_this_devices_clock_waits() {
    let w = world();
    let c = conn();
    let mut device = w.based.clone();
    let (_, t) = takeover(&w);
    let now = TAKEN - standby::AHEAD_MS - 1;
    assert_eq!(
        follow(&c, &mut device, t, now).unwrap(),
        Followed::At(TAKEN - standby::AHEAD_MS)
    );
    // It isn't even seen yet: the wait starts when it can be.
    assert_eq!(
        standby::first_seen(&c, &device.space(), &w.claim.hash()).unwrap(),
        None
    );
}

#[test]
fn the_chain_checks_a_takeover_itself() {
    let w = world();
    let (_, t) = takeover(&w);
    // `append` never follows one: only `follow`, after the wait.
    assert!(w.based.clone().append(t.clone()).is_err());
    // Too soon after the claim, by another device, or naming another designation.
    let signed = |by: &DeviceKeys, at: i64, edit: &dyn Fn(&mut crate::space::chain::Takeover)| {
        let Event::Takeover(mut tk) = t.event().unwrap() else {
            unreachable!()
        };
        edit(&mut tk);
        crate::space::chain::sign_for_tests(
            by,
            &w.based,
            w.based.term() + 1,
            at,
            Event::Takeover(tk),
        )
    };
    let refused = |e: Entry| w.based.clone().append_entry(e, true).is_err();
    assert!(!refused(signed(&w.ben.1, TAKEN, &|_| {})));
    assert!(refused(signed(&w.ben.1, NOW + WAIT_MS - 1, &|_| {})));
    assert!(refused(signed(&w.ben.1, NOW + 8 * DAY, &|_| {})));
    assert!(refused(signed(&w.dee.1, TAKEN, &|tk| {
        tk.new_steward = w.dee.1.id().to_hex()
    })));
    assert!(refused(signed(&w.ben.1, TAKEN, &|tk| {
        tk.standby_entry = dn_sync::b64::encode(&[1; 32])
    })));
    assert!(refused(signed(&w.ben.1, TAKEN, &|tk| {
        tk.old_steward = w.dee.1.id().to_hex()
    })));
    let old_mailbox = w.based.request_mailbox().unwrap().clone();
    assert!(refused(signed(&w.ben.1, TAKEN, &|tk| {
        tk.request_mailbox = old_mailbox.clone()
    })));
    // The standby that is demoted can't take over on that chain.
    let mut demoted = StewardChain::from_parts(w.based.clone(), &w.ana, clock).unwrap();
    demoted
        .set_role(&w.ana, w.ben.0, Role::Editor, &[(w.ben.1.id(), 0)], None)
        .unwrap();
    assert!(
        StewardChain::take_over(
            demoted.chain().clone(),
            &w.ben.1,
            &w.claim,
            w.cosign.as_ref(),
            fresh_mailbox(),
            TAKEN,
            clock
        )
        .is_err()
    );
}

#[test]
fn a_lost_steward_device_is_removed_right_after() {
    let w = world_with(Reason::Lost);
    let (mut sc, _) = takeover(&w);
    // Nothing else comes first.
    assert!(
        sc.checkpoint(&w.ben.1, &Vector::default(), &[0; 32])
            .is_err()
    );
    sc.remove_device(&w.ben.1, w.ana.id(), w.ben.1.id(), 0, None)
        .unwrap();
    sc.set_request_mailbox(&w.ben.1, fresh_mailbox()).unwrap();
    let chain = sc.chain();
    assert!(chain.device(w.ana.id()).unwrap().removed.is_some());
    assert_eq!(chain.epoch(), w.based.epoch() + 1);
    assert!(chain.key_for(&w.ana, chain.epoch()).is_err());
}

#[test]
fn a_stop_during_the_wait_wins_however_the_chains_arrive() {
    // Without a co-signature: in a co-signed space only an entry against the standby wins.
    let w = two_owners();
    // The steward came back an hour after the claim and stopped it.
    let back = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &w.claim.hash()).unwrap();
    });
    let e = first_after(&w, &back);
    // The standby, holding the stop, can't take over.
    assert!(
        StewardChain::take_over(
            back.chain().clone(),
            &w.ben.1,
            &w.claim,
            w.cosign.as_ref(),
            fresh_mailbox(),
            TAKEN,
            clock
        )
        .is_err()
    );
    // It took over anyway, without the stop.
    let (_, t) = takeover(&w);
    // A device holding the stop: the takeover loses.
    let (ca, mut a) = (conn(), back.chain().clone());
    assert_eq!(followed(&ca, &mut a, &t), Followed::Lost);
    // A device that followed the takeover first: the stop wins there too.
    let (cb, mut b) = (conn(), w.based.clone());
    assert!(matches!(followed(&cb, &mut b, &t), Followed::Now { .. }));
    assert_eq!(
        settle_race(&cb, &mut b, e, TAKEN + WAIT_MS).unwrap(),
        Race::Won {
            voided: vec![t.clone()],
            base: w.based.head_pos()
        }
    );
    assert_eq!(a.head(), b.head());
    assert_eq!(b.steward(), w.ana.id());
    assert_eq!(b.voided_base(&t.hash()), Some(w.based.head_pos()));
}

/// Two devices, one holding the old steward's branch and one the takeover's, each given the
/// other; returns both chains, which must agree.
fn both_orders(w: &World, back: &StewardChain, t: &Entry) -> (Chain, Chain) {
    both_orders_of(w, back.chain(), t)
}

/// [`both_orders`], for an old steward's chain that is no longer its own (after a handover).
fn both_orders_of(w: &World, back: &Chain, t: &Entry) -> (Chain, Chain) {
    let e = back.entries()[w.based.entries().len()].clone();
    let (ca, mut a) = (conn(), back.clone());
    let _ = followed(&ca, &mut a, t);
    let (cb, mut b) = (conn(), w.based.clone());
    assert!(matches!(followed(&cb, &mut b, t), Followed::Now { .. }));
    settle_race(&cb, &mut b, e, TAKEN + WAIT_MS).unwrap();
    // The winner's later entries follow on both.
    for entry in &back.entries()[w.based.entries().len()..] {
        if b.steward() == w.ana.id() {
            b.append(entry.clone()).unwrap();
        }
    }
    assert_eq!(a.head(), b.head(), "both devices end on one branch");
    (a, b)
}

#[test]
fn an_old_steward_entry_signed_after_the_takeover_loses() {
    let w = world();
    let (_, t) = takeover(&w);
    let back = old_steward(&w, after_wait, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let (a, _) = both_orders(&w, &back, &t);
    assert_eq!(a.steward(), w.ben.1.id());
    // Signed at the time the takeover counts as signed here, it loses too.
    let same = old_steward(&w, t_time_here, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let (a, _) = both_orders(&w, &same, &t);
    assert_eq!(a.steward(), w.ben.1.id());
}

#[test]
fn an_old_steward_entry_against_the_standby_always_wins() {
    let w = world();
    let (_, t) = takeover(&w);
    let ben = &w.ben;
    type Case<'a> = Box<dyn Fn(&mut StewardChain) + 'a>;
    let cases: Vec<Case> = vec![
        Box::new(|sc| {
            sc.remove_device(&w.ana, ben.1.id(), w.ana.id(), 0, None)
                .unwrap();
            sc.set_request_mailbox(&w.ana, fresh_mailbox()).unwrap();
        }),
        Box::new(|sc| {
            sc.remove_member(&w.ana, ben.0, w.ana.id(), &[(ben.1.id(), 0)], None)
                .unwrap();
            sc.set_request_mailbox(&w.ana, fresh_mailbox()).unwrap();
        }),
        Box::new(|sc| {
            sc.set_role(&w.ana, ben.0, Role::Editor, &[(ben.1.id(), 0)], None)
                .unwrap();
        }),
        Box::new(|sc| {
            sc.set_standby(&w.ana, None, None).unwrap();
        }),
    ];
    for f in cases {
        // Signed a day after the takeover, and still it wins.
        let back = old_steward(&w, after_wait, |sc| f(sc));
        let (a, _) = both_orders(&w, &back, &t);
        assert_eq!(a.steward(), w.ana.id());
        assert_eq!(a.head(), back.chain().head());
    }
}

#[test]
fn a_removal_in_a_voided_branch_stays_in_force() {
    let w = world();
    let (mut ben_sc, t) = takeover(&w);
    // The old steward, back after the takeover, removed Cy: it loses the race.
    let back = old_steward(&w, after_wait, |sc| {
        sc.remove_member(&w.ana, w.cy.0, w.ana.id(), &[(w.cy.1.id(), 0)], None)
            .unwrap();
        sc.set_request_mailbox(&w.ana, fresh_mailbox()).unwrap();
    });
    let removal = first_after(&w, &back);
    let (c, mut a) = (conn(), back.chain().clone());
    crate::space::save(&c, &a).unwrap();
    let Followed::Now { voided } = followed(&c, &mut a, &t) else {
        panic!("the takeover wins")
    };
    assert_eq!(voided.len(), 3);
    // Cy is a member again on the winning chain, but still held here.
    assert!(!a.member(w.cy.0).unwrap().removed);
    assert!(held(&c, &a).unwrap().contains(&w.cy.1.id()));
    assert!(removal::withheld(&c, &a).unwrap().contains(&w.cy.1.id()));
    // A change Cy made under the voided removal is judged where the branches meet.
    let key = GroupKey::from_bytes(ben_sc.key().epoch, ben_sc.key().bytes());
    let on_voided = edit(&w, &key, &w.dee.1, 1, &removal, w.based.head_pos() + 1);
    assert_eq!(judge(&a, &on_voided).unwrap(), Verdict::Accept);
    // Until the new steward dismisses it, or writes the removal itself.
    ben_sc
        .dismiss_removal(&w.ben.1, &[removal.hash()], "superseded")
        .unwrap();
    let dismissed = ben_sc.chain().clone();
    assert!(held(&c, &dismissed).unwrap().is_empty());
    // Or once the new steward removes Cy itself.
    let (mut again, _) = takeover(&w);
    again
        .remove_member(&w.ben.1, w.cy.0, w.ben.1.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    assert!(held(&c, again.chain()).unwrap().is_empty());
    // Stored in place of the voided branch, and reloaded with what the device voided.
    let reloaded = crate::space::load(&c, &a.space(), &w.ana.public())
        .unwrap()
        .unwrap();
    assert_eq!(reloaded.entries(), a.entries());
    assert_eq!(
        reloaded.voided_base(&removal.hash()),
        Some(w.based.head_pos())
    );
    // The voided branch's key comes back for re-sealing.
    let rotated = &voided[1];
    assert_eq!(
        keys_in(&a.space(), std::slice::from_ref(rotated), &w.dee.1)
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_voided_removal_of_the_winning_steward_is_dropped() {
    let w = two_owners_with(Reason::Lost);
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_device(&w.ben.1, w.ana.id(), w.ben.1.id(), 0, None)
        .unwrap();
    ben_sc
        .set_request_mailbox(&w.ben.1, fresh_mailbox())
        .unwrap();
    // The old steward was back an hour after the claim and cleared the designation: with
    // reason `lost`, only an entry against the standby wins.
    let back = old_steward(&w, at_1h, |sc| {
        sc.set_standby(&w.ana, None, None).unwrap();
    });
    let (c, mut b) = (conn(), w.based.clone());
    assert!(matches!(followed(&c, &mut b, &t), Followed::Now { .. }));
    for e in &ben_sc.chain().entries()[w.based.entries().len() + 1..] {
        b.append(e.clone()).unwrap();
    }
    let Race::Won { voided, .. } =
        settle_race(&c, &mut b, first_after(&w, &back), TAKEN + WAIT_MS).unwrap()
    else {
        panic!("clearing the designation wins")
    };
    assert_eq!(voided.len(), 4);
    // The voided branch removed Ana's desktop, now the steward again: that cutoff is dropped.
    assert_eq!(b.steward(), w.ana.id());
    assert!(held(&c, &b).unwrap().is_empty());
}

#[test]
fn two_takeovers_at_one_place_are_a_fork() {
    let w = world();
    let (_, t1) = takeover(&w);
    let (_, t2) = takeover(&w);
    assert_ne!(t1, t2);
    let c = conn();
    let mut device = w.based.clone();
    assert!(matches!(
        followed(&c, &mut device, &t1),
        Followed::Now { .. }
    ));
    assert!(matches!(
        follow(&c, &mut device, t2, TAKEN + WAIT_MS),
        Err(SyncError::ForkedChain)
    ));
    // Two old-steward entries at one place are still a fork.
    let a = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &[1; 32]).unwrap();
    });
    let b = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &[2; 32]).unwrap();
    });
    assert!(matches!(
        a.chain().clone().append(first_after(&w, &b)),
        Err(SyncError::ForkedChain)
    ));
}

#[test]
fn a_takeover_by_a_device_never_named_costs_no_replay() {
    let w = world();
    let (_, t) = takeover(&w);
    let Event::Takeover(mut tk) = t.event().unwrap() else {
        unreachable!()
    };
    tk.new_steward = w.cy.1.id().to_hex();
    let forged = crate::space::chain::sign_for_tests(
        &w.cy.1,
        &w.based,
        w.based.term() + 1,
        TAKEN,
        Event::Takeover(tk),
    );
    let mut held = w.based.clone();
    let back = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &[1; 32]).unwrap();
    });
    held.append(first_after(&w, &back)).unwrap();
    let err = held.append_entry(forged, true).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("no backup owner")));
    // Nor does the standby's own takeover at a place it doesn't rest on, or for a term it
    // doesn't raise by one.
    for term in [w.based.term(), w.based.term() + 2] {
        let e = raw(&w, &w.based, &w.claim, term, TAKEN);
        let err = held.clone().append_entry(e, true).unwrap_err();
        assert!(matches!(err, SyncError::Protocol(m) if m.contains("no backup owner")));
    }
}

/// A `Takeover` by Ben on `chain` with `claim`, signed at `at` for `term`, with no checks
/// on the way: what a dishonest standby could send.
fn raw(w: &World, chain: &Chain, claim: &SignedClaim, term: u64, at: i64) -> Entry {
    let cosign = w.cosign.as_ref().map(|_| {
        message(&standby::cosign_for_tests(
            &w.dee.1,
            claim,
            chain.term(),
            NOW,
        ))
    });
    raw_with(w, chain, claim, term, at, cosign)
}

/// [`raw`], with `cosign` as the co-signature.
fn raw_with(
    w: &World,
    chain: &Chain,
    claim: &SignedClaim,
    term: u64,
    at: i64,
    cosign: Option<crate::space::chain::SignedMessage>,
) -> Entry {
    let (_, entry) = chain.standby().unwrap();
    let tk = crate::space::chain::Takeover {
        new_steward: w.ben.1.id().to_hex(),
        old_steward: w.ana.id().to_hex(),
        based_on: dn_sync::b64::encode(&chain.head()),
        standby_entry: dn_sync::b64::encode(&entry),
        claim: crate::space::chain::SignedMessage {
            bytes: dn_sync::b64::encode(&claim.bytes),
            signature: dn_sync::b64::encode(&claim.signature),
        },
        cosign,
        request_mailbox: fresh_mailbox(),
    };
    crate::space::chain::sign_for_tests(&w.ben.1, chain, term, at, Event::Takeover(tk))
}

fn message(c: &SignedCosign) -> crate::space::chain::SignedMessage {
    crate::space::chain::SignedMessage {
        bytes: dn_sync::b64::encode(&c.bytes),
        signature: dn_sync::b64::encode(&c.signature),
    }
}

#[test]
fn a_takeover_resting_on_a_bad_claim_is_refused() {
    let w = world();
    let next = w.based.term() + 1;
    let take = |claim: SignedClaim| {
        w.based
            .clone()
            .append_entry(raw(&w, &w.based, &claim, next, TAKEN), true)
    };
    // As made, it is accepted; re-signed unchanged, too.
    take(w.claim.clone()).unwrap();
    take(standby::resign(&w.ben.1, &w.claim, |_| {})).unwrap();
    // Naming another steward than the one it replaces.
    let dee = w.dee.1.id().to_hex();
    let c = standby::resign(&w.ben.1, &w.claim, |v| v["old_steward"] = dee.into());
    assert!(take(c).is_err());
    // Naming another signer, or signed by another device than the standby.
    let dee = w.dee.1.id().to_hex();
    let c = standby::resign(&w.ben.1, &w.claim, |v| v["signer"] = dee.into());
    assert!(take(c).is_err());
    let c = standby::resign(&w.dee.1, &w.claim, |_| {});
    assert!(matches!(take(c), Err(SyncError::BadSignature)));
    // On a waiting request that had expired when the claim was signed.
    let old = request::sign(
        &w.dee.1,
        &w.based.space(),
        Ask::Rotate {},
        None,
        NOW - 2 * DAY,
        NOW - DAY,
    )
    .unwrap();
    let waiting = serde_json::json!({
        "bytes": dn_sync::b64::encode(&old.bytes),
        "signature": dn_sync::b64::encode(&old.signature),
    });
    let c = standby::resign(&w.ben.1, &w.claim, |v| v["waiting"] = waiting);
    assert!(take(c).is_err());
    // Resting on another entry than the one before it.
    let c = standby::resign(&w.ben.1, &w.claim, |v| v["based_on"]["pos"] = 1.into());
    assert!(take(c).is_err());
    // Not raising the term by one.
    let e = raw(&w, &w.based, &w.claim, w.based.term(), TAKEN);
    assert!(w.based.clone().append_entry(e, true).is_err());
}

#[test]
fn a_device_named_before_but_replaced_cant_take_over() {
    let w = world();
    // The steward named Dee instead of Ben.
    let mut sc = StewardChain::from_parts(w.based.clone(), &w.ana, clock).unwrap();
    let st = standby_statement(
        &w.dee.1,
        &w.based.space(),
        &w.ana.public(),
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    sc.set_standby(&w.ana, Some((w.dee.1.id(), st)), None)
        .unwrap();
    let chain = sc.chain().clone();
    let (_, entry) = chain.standby().unwrap();
    // Ben signs a claim and a takeover on that chain naming the designation that stands.
    let (head, pos) = (dn_sync::b64::encode(&chain.head()), chain.head_pos());
    let claim = standby::resign(&w.ben.1, &w.claim, |v| {
        v["standby_entry"] = dn_sync::b64::encode(&entry).into();
        v["based_on"] = serde_json::json!({ "hash": head, "pos": pos });
    });
    let tk = crate::space::chain::Takeover {
        new_steward: w.ben.1.id().to_hex(),
        old_steward: w.ana.id().to_hex(),
        based_on: dn_sync::b64::encode(&chain.head()),
        standby_entry: dn_sync::b64::encode(&entry),
        claim: crate::space::chain::SignedMessage {
            bytes: dn_sync::b64::encode(&claim.bytes),
            signature: dn_sync::b64::encode(&claim.signature),
        },
        cosign: Some(message(&standby::cosign_for_tests(&w.cy.1, &claim, 0, NOW))),
        request_mailbox: fresh_mailbox(),
    };
    let e = crate::space::chain::sign_for_tests(
        &w.ben.1,
        &chain,
        chain.term() + 1,
        TAKEN,
        Event::Takeover(tk),
    );
    let err = chain.clone().append_entry(e, true).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("backup owner that stands")));
}

#[test]
fn the_race_wording() {
    assert_eq!(
        race_notice("Ben's desktop", "Ana's laptop", "Ben's desktop", 2),
        "Ben's desktop and Ana's laptop both acted as steward. Ben's desktop stays steward. 2 \
         changes were undone; removals were kept."
    );
    assert!(lost_notice("Ben's desktop", "10:00").starts_with("Ben's desktop took over"));
}

/// `author`'s change `seq` with one plain edit, made under the entry `head` at `head_pos`.
fn edit(
    w: &World,
    key: &GroupKey,
    author: &DeviceKeys,
    seq: u64,
    head: &Entry,
    head_pos: u64,
) -> Opened {
    let op = Op::Put {
        collection: "project_file".into(),
        id: format!("f{seq}"),
        fields: Default::default(),
    };
    sealed(w, key, author, seq, head.hash(), head_pos, vec![op])
}

fn sealed(
    w: &World,
    key: &GroupKey,
    author: &DeviceKeys,
    seq: u64,
    head: [u8; 32],
    head_pos: u64,
    ops: Vec<Op>,
) -> Opened {
    let mut deps = Vector::default();
    deps.set(author.id(), seq - 1);
    let c = SpaceChange {
        change: Change {
            group: w.based.space(),
            epoch: key.epoch,
            author: author.id(),
            seq,
            deps,
            hlc: Hlc::from_parts(1_000 + seq, 0),
            ops,
        },
        head,
        head_pos,
    };
    open(&seal(&c, author, key).unwrap(), key).unwrap()
}

#[test]
fn without_a_co_signer_a_claim_too_old_at_first_sight_is_never_followed() {
    let w = two_owners();
    let (_, t) = takeover(&w);
    let c = conn();
    let mut device = w.based.clone();
    // First seen more than 7 days after the claim's date, with its takeover.
    let late = NOW + standby::MAX_AGE_MS + 1;
    assert_eq!(
        follow(&c, &mut device, t.clone(), late).unwrap(),
        Followed::Refused(standby::Refused::Expired)
    );
    assert_eq!(
        standby::first_seen(&c, &device.space(), &w.claim.hash()).unwrap(),
        None
    );
    assert_eq!(device.head(), w.based.head());
}

#[test]
fn forgetting_old_claims_doesnt_restart_a_wait_during_a_race() {
    let w = world();
    let (_, t) = takeover(&w);
    // This device holds an old-steward entry signed after the takeover, so it stopped the
    // claim here; the takeover still wins the race.
    let back = old_steward(&w, after_wait, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let c = conn();
    let mut device = back.chain().clone();
    assert_eq!(
        follow(&c, &mut device, t.clone(), TAKEN).unwrap(),
        Followed::At(TAKEN + WAIT_MS)
    );
    assert_eq!(standby::settle(&c, &device, TAKEN + HOUR).unwrap(), 0);
    assert!(matches!(
        follow(&c, &mut device, t, TAKEN + WAIT_MS).unwrap(),
        Followed::Now { .. }
    ));
}

#[test]
fn a_device_named_after_a_place_cant_sign_a_takeover_there() {
    let w = world();
    // The old steward wrote an entry at the claim's place, then named Dee.
    let back = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        let st = standby_statement(
            &w.dee.1,
            &w.based.space(),
            &w.ana.public(),
            0,
            NOW,
            NOW + DAY,
        )
        .unwrap();
        sc.set_standby(&w.ana, Some((w.dee.1.id(), st)), None)
            .unwrap();
    });
    // Dee signs a takeover at that earlier place: refused before any replay.
    let Event::Takeover(mut tk) = takeover(&w).1.event().unwrap() else {
        unreachable!()
    };
    tk.new_steward = w.dee.1.id().to_hex();
    let forged = crate::space::chain::sign_for_tests(
        &w.dee.1,
        &w.based,
        w.based.term() + 1,
        TAKEN,
        Event::Takeover(tk),
    );
    let err = back.chain().clone().append_entry(forged, true).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("no backup owner of that place")));
}

#[test]
fn an_entry_held_again_is_no_longer_judged_as_voided() {
    let w = world();
    let back = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let e = first_after(&w, &back);
    let mut chain = w.based.clone();
    chain.note_voided(e.hash(), w.based.head_pos());
    chain.append(e.clone()).unwrap();
    assert_eq!(chain.voided_base(&e.hash()), None);
}

#[test]
fn if_keeping_the_voided_branch_fails_the_chain_is_unchanged() {
    let w = world();
    let (_, t) = takeover(&w);
    let back = old_steward(&w, after_wait, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let c = conn();
    let mut device = back.chain().clone();
    crate::space::save(&c, &device).unwrap();
    assert!(matches!(
        follow(&c, &mut device, t.clone(), TAKEN).unwrap(),
        Followed::At(_)
    ));
    c.execute_batch("ALTER TABLE sync_space_voided RENAME TO gone")
        .unwrap();
    assert!(follow(&c, &mut device, t, TAKEN + WAIT_MS).is_err());
    assert_eq!(device.head(), back.chain().head());
    c.execute_batch("ALTER TABLE gone RENAME TO sync_space_voided")
        .unwrap();
    // Nothing was stored: neither the chain nor the record of following.
    let stored = crate::space::load(&c, &device.space(), &w.ana.public())
        .unwrap()
        .unwrap();
    assert_eq!(stored.head(), back.chain().head());
    let followed: i64 = c
        .query_row("SELECT count(*) FROM sync_space_followed", [], |r| r.get(0))
        .unwrap();
    assert_eq!(followed, 0);
}

#[test]
fn a_device_that_kept_its_branch_learns_the_other_branchs_cutoffs() {
    let w = two_owners();
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_member(&w.ben.1, w.cy.0, w.ben.1.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    let ben_branch = ben_sc.chain().entries()[w.based.entries().len()..].to_vec();
    // The old steward stopped the claim an hour in: its branch wins everywhere.
    let back = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &w.claim.hash()).unwrap();
    });
    let c = conn();
    let mut device = back.chain().clone();
    assert_eq!(followed(&c, &mut device, &t), Followed::Lost);
    assert!(held(&c, &device).unwrap().is_empty());
    keep_losing_branch(&c, &mut device, &ben_branch, TAKEN + WAIT_MS).unwrap();
    assert!(held(&c, &device).unwrap().contains(&w.cy.1.id()));
    assert_eq!(device.head(), back.chain().head());
    // One losing branch per place: a second one there isn't kept.
    let err = keep_losing_branch(&c, &mut device, &ben_branch[..1], TAKEN + WAIT_MS);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("kept already")));
    // Nor one too long, or with more cutoffs than a change of urgent removals.
    let mut fresh = back.chain().clone();
    let long = vec![ben_branch[0].clone(); MAX_LOSING_ENTRIES + 1];
    let err = keep_losing_branch(&conn(), &mut fresh, &long, TAKEN + WAIT_MS);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("that long")));
    let removal = ben_branch
        .iter()
        .find(|e| matches!(e.event(), Ok(Event::RemoveMember(_))))
        .unwrap();
    let cutting = vec![removal.clone(); marks::MAX_PER_CHANGE + 1];
    let err = keep_losing_branch(&conn(), &mut fresh, &cutting, TAKEN + WAIT_MS);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("cutoffs")));
    // A week on, the voided entries that cut nobody off are forgotten; the removal stays.
    let space = device.space();
    assert_eq!(
        prune(&c, &space, TAKEN + WAIT_MS + VOIDED_TTL_MS).unwrap(),
        0
    );
    let gone = prune(&c, &space, TAKEN + WAIT_MS + VOIDED_TTL_MS + 1).unwrap();
    assert_eq!(gone, ben_branch.len() - 1);
    assert!(held(&c, &device).unwrap().contains(&w.cy.1.id()));
    // A branch that would win isn't taken this way.
    let late = old_steward(&w, after_wait, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let mut other = late.chain().clone();
    assert!(keep_losing_branch(&conn(), &mut other, &ben_branch, TAKEN + WAIT_MS).is_err());
}

#[test]
fn a_backup_owner_named_before_but_replaced_signs_no_takeover() {
    let w = world();
    // Ana names Dee instead of Ben, then writes one more entry.
    let st = standby_statement(
        &w.dee.1,
        &w.based.space(),
        &w.ana.public(),
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let renamed = old_steward(&w, at_1h, |sc| {
        sc.set_standby(&w.ana, Some((w.dee.1.id(), st)), None)
            .unwrap();
        sc.standby_stop(&w.ana, &[1; 32]).unwrap();
    });
    let full = renamed.chain().clone();
    let before_last = full.prefix(full.entries().len() - 1).unwrap();
    // Ben's takeover resting on the entry that named Dee, at the head of that chain and as
    // a race on the full one: refused from the signer alone.
    let Event::Takeover(mut tk) = raw(&w, &w.based, &w.claim, w.based.term() + 1, TAKEN)
        .event()
        .unwrap()
    else {
        unreachable!()
    };
    tk.based_on = dn_sync::b64::encode(&before_last.head());
    let t = crate::space::chain::sign_for_tests(
        &w.ben.1,
        &before_last,
        before_last.term() + 1,
        TAKEN,
        Event::Takeover(tk),
    );
    for chain in [&before_last, &full] {
        assert!(chain.check_signer(&t).is_err());
        let err = chain.clone().append_entry(t.clone(), true).unwrap_err();
        assert!(matches!(err, SyncError::Protocol(m) if m.contains("backup owner")));
        let mut held = chain.clone();
        assert!(follow(&conn(), &mut held, t.clone(), TAKEN + WAIT_MS).is_err());
        assert_eq!(held.head(), chain.head());
    }
    // Dated ahead of this device's clock, it is refused at once, not held to wait for.
    let ahead = crate::space::chain::sign_for_tests(
        &w.ben.1,
        &before_last,
        before_last.term() + 1,
        TAKEN + 10 * DAY,
        t.event().unwrap(),
    );
    let mut held = full.clone();
    assert!(follow(&conn(), &mut held, ahead, TAKEN).is_err());
    // Ben's own takeover on the claim's place still races Ana's entry there.
    let ok = raw(&w, &w.based, &w.claim, w.based.term() + 1, TAKEN);
    full.check_signer(&ok).unwrap();
}

#[test]
fn a_chain_from_another_device_with_a_takeover_is_refused_whole() {
    let w = world();
    let (ben_sc, t) = takeover(&w);
    let theirs = ben_sc.chain().entries().to_vec();
    // From a peer, the takeover would skip this device's checks and wait.
    let err = Chain::from_entries(&theirs, &w.ana.public()).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("takeover")));
    // The same chain, stored by a device that followed it, loads.
    let c = conn();
    let mut mine = w.based.clone();
    assert!(matches!(followed(&c, &mut mine, &t), Followed::Now { .. }));
    crate::space::save(&c, &mine).unwrap();
    let loaded = crate::space::load(&c, &mine.space(), &w.ana.public())
        .unwrap()
        .unwrap();
    assert_eq!(loaded.head(), ben_sc.chain().head());
    // Without a takeover, a peer's chain is read as before.
    Chain::from_entries(w.based.entries(), &w.ana.public()).unwrap();
}

#[test]
fn the_chain_takes_a_takeover_only_with_a_third_owners_co_signature() {
    let w = world();
    let next = w.based.term() + 1;
    let take = |cosign| {
        w.based
            .clone()
            .append_entry(raw_with(&w, &w.based, &w.claim, next, TAKEN, cosign), true)
    };
    assert!(take(w.cosign.as_ref().map(message)).is_ok());
    // None, or one by the steward's person, the standby's, an editor, or for another term.
    let refused = |cosign: Option<crate::space::chain::SignedMessage>| {
        assert!(matches!(take(cosign), Err(SyncError::Protocol(_))));
    };
    refused(None);
    for by in [&w.ana, &w.ben.1, &w.cy.1] {
        refused(Some(message(&standby::cosign_for_tests(
            by,
            &w.claim,
            w.based.term(),
            NOW,
        ))));
    }
    refused(Some(message(&standby::cosign_for_tests(
        &w.dee.1, &w.claim, next, NOW,
    ))));
    // The standby can't take over without one either.
    assert!(
        StewardChain::take_over(
            w.based.clone(),
            &w.ben.1,
            &w.claim,
            None,
            fresh_mailbox(),
            TAKEN,
            clock
        )
        .is_err()
    );
}

#[test]
fn without_a_co_signer_a_stop_signed_during_this_devices_wait_beats_the_takeover() {
    let w = two_owners();
    assert!(w.cosign.is_none());
    let (_, t) = takeover(&w);
    // Signed an hour after the takeover, but before this device could follow it.
    let back = old_steward(&w, at_26h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let (a, _) = both_orders(&w, &back, &t);
    assert_eq!(a.steward(), w.ana.id());
    // A minute before the takeover counts as signed here, still.
    let just = old_steward(
        &w,
        || t_time_here() - 60_000,
        |sc| {
            sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        },
    );
    let (a, _) = both_orders(&w, &just, &t);
    assert_eq!(a.steward(), w.ana.id());
    // From then on, the takeover wins.
    let at = old_steward(&w, t_time_here, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let (a, _) = both_orders(&w, &at, &t);
    assert_eq!(a.steward(), w.ben.1.id());
    assert_eq!(t_time(&t, TAKEN).unwrap(), t_time_here());
    // A takeover dated later than that counts from its own date.
    assert_eq!(t_time(&t, NOW - WAIT_MS).unwrap(), TAKEN);
}

#[test]
fn a_co_signed_offline_takeover_loses_only_to_an_entry_against_the_standby() {
    let w = world();
    let (_, t) = takeover(&w);
    // A benign old-steward entry loses, whatever date it carries: before the claim, during
    // the wait, or after.
    for when in [at_1h as fn() -> i64, || TAKEN - 1, at_26h] {
        let back = old_steward(&w, when, |sc| {
            sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        });
        let (a, _) = both_orders(&w, &back, &t);
        assert_eq!(a.steward(), w.ben.1.id());
    }
    // A stop too, once the takeover exists.
    let stop = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &w.claim.hash()).unwrap();
    });
    let (a, _) = both_orders(&w, &stop, &t);
    assert_eq!(a.steward(), w.ben.1.id());
    // Removing the standby wins.
    let removed = old_steward(&w, at_1h, |sc| {
        sc.remove_device(&w.ana, w.ben.1.id(), w.ana.id(), 0, None)
            .unwrap();
    });
    let (a, _) = both_orders(&w, &removed, &t);
    assert_eq!(a.steward(), w.ana.id());
}

#[test]
fn a_takeover_comes_a_day_after_its_co_signature() {
    let w = world();
    let next = w.based.term() + 1;
    // Co-signed an hour after the claim: the takeover can't come a day after the claim.
    let late = standby::cosign_for_tests(&w.dee.1, &w.claim, w.based.term(), NOW + HOUR);
    let at = |when| {
        w.based.clone().append_entry(
            raw_with(&w, &w.based, &w.claim, next, when, Some(message(&late))),
            true,
        )
    };
    assert!(matches!(at(NOW + WAIT_MS), Err(SyncError::Protocol(m)) if m.contains("co-signature")));
    assert!(matches!(
        at(NOW + HOUR + WAIT_MS - 1),
        Err(SyncError::Protocol(_))
    ));
    assert!(at(NOW + HOUR + WAIT_MS).is_ok());
    // Nor does the standby write one sooner.
    let take = |when| {
        StewardChain::take_over(
            w.based.clone(),
            &w.ben.1,
            &w.claim,
            Some(&late),
            fresh_mailbox(),
            when,
            clock,
        )
    };
    assert!(take(NOW + HOUR + WAIT_MS - 1).is_err());
    assert!(take(NOW + HOUR + WAIT_MS).is_ok());
}

#[test]
fn without_a_co_signer_and_reason_lost_only_an_entry_against_the_standby_wins() {
    let w = two_owners_with(Reason::Lost);
    let (_, t) = takeover(&w);
    // The lost key's stop, an hour after the claim: the takeover wins.
    let stop = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &w.claim.hash()).unwrap();
    });
    let (c, mut device) = (conn(), stop.chain().clone());
    assert!(matches!(
        followed(&c, &mut device, &t),
        Followed::Now { .. }
    ));
    assert_eq!(device.steward(), w.ben.1.id());
    // Removing the standby, an hour after the claim, wins.
    let removed = old_steward(&w, at_1h, |sc| {
        sc.remove_device(&w.ana, w.ben.1.id(), w.ana.id(), 0, None)
            .unwrap();
    });
    let (c, mut device) = (conn(), removed.chain().clone());
    assert_eq!(followed(&c, &mut device, &t), Followed::Lost);
}

#[test]
fn the_race_closes_a_day_after_following_and_the_lost_removal_stands() {
    let w = two_owners_with(Reason::Lost);
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_device(&w.ben.1, w.ana.id(), w.ben.1.id(), 0, None)
        .unwrap();
    let after = ben_sc.chain().entries()[w.based.entries().len() + 1..].to_vec();
    // The lost key clears the designation, back-dated to before the claim's wait ended.
    let back = old_steward(&w, at_1h, |sc| {
        sc.set_standby(&w.ana, None, None).unwrap();
    });
    let e = first_after(&w, &back);
    let follow_here = |c: &rusqlite::Connection| {
        let mut device = w.based.clone();
        assert!(matches!(followed(c, &mut device, &t), Followed::Now { .. }));
        for e in &after {
            device.append(e.clone()).unwrap();
        }
        device
    };
    // Within a day of following, it still wins.
    let c = conn();
    let mut device = follow_here(&c);
    assert!(matches!(
        settle_race(&c, &mut device, e.clone(), after_wait() + RACE_WINDOW_MS).unwrap(),
        Race::Won { .. }
    ));
    // After that, it is refused, and the removal of the old steward's device stands.
    let c = conn();
    let mut device = follow_here(&c);
    let err = settle_race(
        &c,
        &mut device,
        e.clone(),
        after_wait() + RACE_WINDOW_MS + 1,
    );
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("settled")));
    assert_eq!(device.steward(), w.ben.1.id());
    assert!(device.device(w.ana.id()).unwrap().removed.is_some());
    let err = keep_losing_branch(&c, &mut device, &[e], after_wait() + RACE_WINDOW_MS + 1);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("settled")));
    // A device that followed by winning a race closes it a day later too.
    let ordinary = old_steward(&w, after_wait, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let (c, mut device) = (conn(), ordinary.chain().clone());
    assert!(matches!(
        followed(&c, &mut device, &t),
        Followed::Now { .. }
    ));
    let late = after_wait() + RACE_WINDOW_MS;
    assert!(settle_race(&c, &mut device.clone(), first_after(&w, &back), late).is_ok());
    assert!(settle_race(&c, &mut device, first_after(&w, &back), late + 1).is_err());
    // A device with no record of following has no race to settle.
    let mut fresh = device.clone();
    assert!(settle_race(&conn(), &mut fresh, first_after(&w, &back), after_wait()).is_err());
}

#[test]
fn following_at_the_head_stores_the_chain_with_the_record() {
    let w = world();
    let (_, t) = takeover(&w);
    let (c, mut device) = (conn(), w.based.clone());
    assert!(matches!(
        followed(&c, &mut device, &t),
        Followed::Now { .. }
    ));
    let stored = crate::space::load(&c, &device.space(), &w.ana.public())
        .unwrap()
        .unwrap();
    assert_eq!(stored.head(), t.hash());
}

#[test]
fn the_standby_that_took_over_closes_its_race_too() {
    // No co-signature, so its own record decides when its takeover counts as signed.
    let w = two_owners();
    let (sc, _) = takeover(&w);
    let c = conn();
    // Recorded an hour after it signed.
    let recorded = TAKEN + HOUR;
    took_over(&c, sc.chain(), recorded).unwrap();
    let mut chain = sc.chain().clone();
    let back = old_steward(
        &w,
        || TAKEN + HOUR / 2,
        |sc| {
            sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        },
    );
    // Its takeover counts as signed when it signed it: no wait of its own came after.
    assert_eq!(
        settle_race(&c, &mut chain.clone(), first_after(&w, &back), recorded).unwrap(),
        Race::Kept
    );
    let err = settle_race(
        &c,
        &mut chain,
        first_after(&w, &back),
        recorded + RACE_WINDOW_MS + 1,
    );
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("settled")));
    // Only at a takeover.
    assert!(took_over(&c, back.chain(), TAKEN).is_err());
}

#[test]
fn a_later_takeover_at_the_same_place_has_a_race_of_its_own() {
    let w = world();
    let c = conn();
    let space = w.based.space();
    record_followed(&c, &space, (5, NOW, TAKEN)).unwrap();
    record_followed(&c, &space, (5, NOW + DAY, TAKEN + DAY)).unwrap();
    assert_eq!(
        followed_at(&c, &space, 5).unwrap(),
        (NOW + DAY, TAKEN + DAY)
    );
}

#[test]
fn a_takeover_comes_through_a_removal_the_steward_didnt_finish() {
    let w = world();
    let mut sc = StewardChain::from_parts(w.based.clone(), &w.ana, clock).unwrap();
    let [removed, rotated] = sc
        .remove_member(&w.ana, w.cy.0, w.ana.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    // Gone before the rotation, or before the new request mailbox.
    for (entries, rotates) in [
        (vec![removed.clone()], true),
        (vec![removed, rotated], false),
    ] {
        let mut chain = w.based.clone();
        for e in entries {
            chain.append(e).unwrap();
        }
        assert!(chain.rekey_pending());
        let waiting = request::sign(
            &w.ben.1,
            &chain.space(),
            Ask::Rotate {},
            None,
            NOW,
            NOW + DAY,
        )
        .unwrap();
        let c = claim(&w.ben.1, &chain, &waiting, Reason::Offline, NOW)
            .unwrap()
            .unwrap();
        let cs = standby::cosign(&w.dee.1, &chain, &c, NOW).unwrap().unwrap();
        let (mut ben, _) = StewardChain::take_over(
            chain,
            &w.ben.1,
            &c,
            Some(&cs),
            fresh_mailbox(),
            TAKEN,
            clock,
        )
        .unwrap();
        // The new steward rotates next if the old one didn't; the takeover named the mailbox.
        assert_eq!(ben.chain().rekey_pending(), rotates);
        if rotates {
            assert!(
                ben.checkpoint(&w.ben.1, &Vector::default(), &[1; 32])
                    .is_err()
            );
            ben.rotate(&w.ben.1, None).unwrap();
            ben.set_request_mailbox(&w.ben.1, fresh_mailbox()).unwrap();
        }
        assert!(!ben.chain().rekey_pending());
        assert!(ben.chain().member(w.cy.0).unwrap().removed);
    }
}

#[test]
fn a_losing_takeover_branch_is_kept_only_while_its_race_could_run() {
    let w = two_owners();
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_member(&w.ben.1, w.cy.0, w.ben.1.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    let ben_branch = ben_sc.chain().entries()[w.based.entries().len()..].to_vec();
    let back = old_steward(&w, at_1h, |sc| {
        sc.standby_stop(&w.ana, &w.claim.hash()).unwrap();
    });
    // This device first saw the claim at `TAKEN`: it could have followed a day later, and
    // that race closes a day after that.
    let closes = TAKEN + WAIT_MS + RACE_WINDOW_MS;
    for (now, kept) in [(closes, true), (closes + 1, false)] {
        let (c, mut device) = (conn(), back.chain().clone());
        assert_eq!(followed(&c, &mut device, &t), Followed::Lost);
        let r = keep_losing_branch(&c, &mut device, &ben_branch, now);
        assert_eq!(r.is_ok(), kept, "{r:?}");
        assert_eq!(held(&c, &device).unwrap().contains(&w.cy.1.id()), kept);
    }
}

#[test]
fn a_takeover_dated_ahead_that_fails_its_checks_is_refused_not_awaited() {
    let w = world();
    let next = w.based.term() + 1;
    // No co-signature, where one is needed, and dated a day ahead of this device.
    let t = raw_with(&w, &w.based, &w.claim, next, TAKEN, None);
    let mut device = w.based.clone();
    assert!(follow(&conn(), &mut device, t, TAKEN - DAY).is_err());
}

/// A device that was offline for the whole window holds the old steward's entry as an
/// ordinary one, then gets the claim and the takeover at once, 6 days after the claim: it
/// follows a day later, before the claim ends.
fn offline_all_along(
    w: &World,
    back: &StewardChain,
    t: &Entry,
) -> (rusqlite::Connection, Chain, Followed) {
    offline_until(w, back, t, TAKEN + 5 * DAY)
}

/// [`offline_all_along`], coming back at `late`.
fn offline_until(
    w: &World,
    back: &StewardChain,
    t: &Entry,
    late: i64,
) -> (rusqlite::Connection, Chain, Followed) {
    let c = conn();
    let mut device = w.based.clone();
    for e in &back.chain().entries()[w.based.entries().len()..] {
        device.append(e.clone()).unwrap();
    }
    assert!(matches!(
        follow(&c, &mut device, t.clone(), late).unwrap(),
        Followed::At(_)
    ));
    let followed = follow(&c, &mut device, t.clone(), late + WAIT_MS).unwrap();
    (c, device, followed)
}

#[test]
fn co_signed_and_lost_nothing_the_old_key_signs_there_counts() {
    let w = world_with(Reason::Lost);
    let (_, t) = takeover(&w);
    // Back-dated to an hour after the claim: it removes the standby, then Cy.
    let thief = old_steward(&w, at_1h, |sc| {
        sc.remove_device(&w.ana, w.ben.1.id(), w.ana.id(), 0, None)
            .unwrap();
        sc.set_request_mailbox(&w.ana, fresh_mailbox()).unwrap();
        sc.remove_member(&w.ana, w.cy.0, w.ana.id(), &[(w.cy.1.id(), 0)], None)
            .unwrap();
        sc.set_request_mailbox(&w.ana, fresh_mailbox()).unwrap();
    });
    // Every device ends on the takeover: online ones, and one offline for the whole window.
    let (a, _) = both_orders(&w, &thief, &t);
    assert_eq!(a.steward(), w.ben.1.id());
    let (c, device, outcome) = offline_all_along(&w, &thief, &t);
    assert!(matches!(outcome, Followed::Now { .. }));
    assert_eq!(device.steward(), w.ben.1.id());
    // The old key's removal of Cy doesn't stand.
    assert!(held(&c, &device).unwrap().is_empty());
    // Nor is a branch of it kept from another device.
    let (c, mut fresh) = (conn(), w.based.clone());
    assert!(matches!(followed(&c, &mut fresh, &t), Followed::Now { .. }));
    let branch = thief.chain().entries()[w.based.entries().len()..].to_vec();
    let err = keep_losing_branch(&c, &mut fresh, &branch, after_wait());
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("agreed was lost")));
}

#[test]
fn co_signed_and_offline_a_device_offline_all_along_decides_as_the_others() {
    let w = world();
    let (_, t) = takeover(&w);
    // A benign entry dated before the takeover: the takeover wins there too.
    let benign = old_steward(
        &w,
        || TAKEN - 1,
        |sc| {
            sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        },
    );
    let (_, device, outcome) = offline_all_along(&w, &benign, &t);
    assert!(matches!(outcome, Followed::Now { .. }));
    assert_eq!(device.steward(), w.ben.1.id());
    // Removing the standby: the old steward's entry wins there, as on every device.
    let removed = old_steward(&w, at_1h, |sc| {
        sc.remove_device(&w.ana, w.ben.1.id(), w.ana.id(), 0, None)
            .unwrap();
    });
    let (_, device, outcome) = offline_all_along(&w, &removed, &t);
    assert_eq!(outcome, Followed::Lost);
    assert_eq!(device.steward(), w.ana.id());
}

#[test]
fn without_a_co_signer_a_late_old_steward_entry_is_held_and_loses_to_the_takeover() {
    let w = two_owners();
    let (_, t) = takeover(&w);
    let back = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
        sc.checkpoint(&w.ana, &Vector::default(), &[2; 32]).unwrap();
    });
    let e = first_after(&w, &back);
    let second = back.chain().entries()[w.based.entries().len() + 1].clone();
    let c = conn();
    let mut device = w.based.clone();
    // This device saw the claim at `NOW`.
    let read = standby::check(&device, &w.claim, None, NOW)
        .unwrap()
        .unwrap();
    standby::see(&c, &device, &read, NOW).unwrap();
    // Within its wait and the race window, the entry applies.
    assert_eq!(
        hold_until(&c, &device, &e, NOW + HOLD_AFTER_MS).unwrap(),
        None
    );
    // After that, it is held until the claim can no longer be taken over.
    let until = NOW + standby::MAX_AGE_MS + WAIT_MS;
    assert_eq!(
        hold_until(&c, &device, &e, NOW + HOLD_AFTER_MS + 1).unwrap(),
        Some(until)
    );
    assert_eq!(hold_until(&c, &device, &e, until + 1).unwrap(), None);
    // Only the next entry, at the claim's place: not one past it, nor one on a chain that
    // has moved past `based_on`.
    let after = NOW + HOLD_AFTER_MS + 1;
    assert_eq!(hold_until(&c, &device, &second, after).unwrap(), None);
    let mut moved = device.clone();
    moved.append(e.clone()).unwrap();
    assert_eq!(hold_until(&c, &moved, &second, after).unwrap(), None);
    // The takeover comes meanwhile and is followed; the held entry then comes too late.
    let late = NOW + HOLD_AFTER_MS + HOUR;
    assert!(matches!(
        follow(&c, &mut device, t.clone(), late).unwrap(),
        Followed::Now { .. }
    ));
    let err = settle_race(&c, &mut device, e, late);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("settled")));
    // In a co-signed space nothing is held: signed data decides.
    let w2 = world();
    let c2 = conn();
    let read = standby::check(&w2.based, &w2.claim, w2.cosign.as_ref(), NOW)
        .unwrap()
        .unwrap();
    standby::see(&c2, &w2.based, &read, NOW).unwrap();
    let back2 = old_steward(&w2, at_1h, |sc| {
        sc.checkpoint(&w2.ana, &Vector::default(), &[1; 32])
            .unwrap();
    });
    let e2 = first_after(&w2, &back2);
    assert_eq!(
        hold_until(&c2, &w2.based, &e2, NOW + HOLD_AFTER_MS + 1).unwrap(),
        None
    );
}

/// The residual of a space with no third owner (A1.5): a device that never saw the claim
/// until the window was over can't tell a late honest stop from a back-dated one, and ranks
/// by the date the old key gave it.
#[test]
fn without_a_co_signer_a_device_offline_all_along_takes_the_old_keys_date() {
    let w = two_owners();
    let (_, t) = takeover(&w);
    let back_dated = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    // Back within the claim's 7 days, it ranks by that date.
    let (_, device, outcome) = offline_all_along(&w, &back_dated, &t);
    assert_eq!(outcome, Followed::Lost);
    assert_eq!(device.steward(), w.ana.id());
    // Back later, it doesn't take the claim at all.
    let c = conn();
    let mut late = back_dated.chain().clone();
    let at = NOW + standby::MAX_AGE_MS + 2 * DAY;
    assert_eq!(
        follow(&c, &mut late, t.clone(), at).unwrap(),
        Followed::Refused(standby::Refused::Expired)
    );
    assert_eq!(late.steward(), w.ana.id());
}

#[test]
fn with_a_co_signer_a_device_still_at_based_on_catches_up_after_7_days_within_30() {
    for reason in [Reason::Offline, Reason::Lost] {
        let w = world_with(reason);
        let (_, t) = takeover(&w);
        let c = conn();
        let mut device = w.based.clone();
        let late = NOW + standby::MAX_AGE_MS + 2 * DAY;
        assert_eq!(
            follow(&c, &mut device, t.clone(), late).unwrap(),
            Followed::At(late + WAIT_MS)
        );
        // Forgetting old claims doesn't forget it during its wait.
        assert_eq!(standby::settle(&c, &device, late + WAIT_MS - 1).unwrap(), 0);
        assert_eq!(
            follow(&c, &mut device, t.clone(), late + WAIT_MS - 1).unwrap(),
            Followed::At(late + WAIT_MS)
        );
        assert!(matches!(
            follow(&c, &mut device, t.clone(), late + WAIT_MS).unwrap(),
            Followed::Now { .. }
        ));
        assert_eq!(device.steward(), w.ben.1.id());
    }
    // Up to 30 days after the co-signature (signed at `NOW`), not after.
    let w = world();
    let (_, t) = takeover(&w);
    let cap = NOW + standby::MAX_LATE_MS;
    let (c, mut device) = (conn(), w.based.clone());
    assert_eq!(
        follow(&c, &mut device, t.clone(), cap).unwrap(),
        Followed::At(cap + WAIT_MS)
    );
    for at in [cap + 1, NOW + 200 * DAY] {
        let (c, mut device) = (conn(), w.based.clone());
        assert_eq!(
            follow(&c, &mut device, t.clone(), at).unwrap(),
            Followed::Refused(standby::Refused::Expired)
        );
        assert_eq!(device.head(), w.based.head());
    }
}

#[test]
fn with_a_co_signer_a_claim_past_its_end_voids_nothing_on_a_device_with_later_entries() {
    let w = world();
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_member(&w.ben.1, w.cy.0, w.ben.1.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    let back = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    // Refused at first sight already, even inside the 24 hours before the claim ends.
    for at in [
        NOW + standby::MAX_AGE_MS + HOUR,
        NOW + standby::MAX_AGE_MS + 2 * DAY,
        NOW + 200 * DAY,
    ] {
        let (c, mut device) = (conn(), back.chain().clone());
        assert_eq!(
            follow(&c, &mut device, t.clone(), at).unwrap(),
            Followed::Refused(standby::Refused::Expired)
        );
        assert_eq!(device.steward(), w.ana.id());
        // Nor is its branch kept as a losing one, cutoffs and all.
        let branch = ben_sc.chain().entries()[w.based.entries().len()..].to_vec();
        let err = keep_losing_branch(&c, &mut device, &branch, at);
        // Before the claim ends, this device never saw it (the 7-day check refused it);
        // after, the claim's end refuses the branch first.
        let why = if at > NOW + standby::MAX_AGE_MS + WAIT_MS {
            "that takeover came after its claim could be taken over: not kept"
        } else {
            "a takeover whose claim this device hasn't seen: follow it first"
        };
        assert!(matches!(err, Err(SyncError::Protocol(m)) if m == why));
        assert!(held(&c, &device).unwrap().is_empty());
    }
    // A device that saw the claim in time, then got entries after `based_on`, refuses the
    // takeover once the claim has ended, though its first sight is recorded.
    let c = conn();
    let read = standby::check(&w.based, &w.claim, w.cosign.as_ref(), NOW)
        .unwrap()
        .unwrap();
    standby::see(&c, &w.based, &read, NOW).unwrap();
    let mut device = back.chain().clone();
    let end = NOW + standby::MAX_AGE_MS + WAIT_MS;
    assert_eq!(
        follow(&c, &mut device, t.clone(), end + 1).unwrap(),
        Followed::Refused(standby::Refused::Expired)
    );
    assert_eq!(device.steward(), w.ana.id());
    let branch = ben_sc.chain().entries()[w.based.entries().len()..].to_vec();
    let err = keep_losing_branch(&c, &mut device, &branch, end + 1);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("could be taken over")));
}

#[test]
fn a_co_signature_dated_late_doesnt_stretch_the_30_days() {
    let mut w = world();
    // A colluding co-signer dates its co-signature 6 days after the claim; the takeover
    // comes a day after that, within the claim's 7 days.
    w.cosign = Some(standby::cosign_for_tests(
        &w.dee.1,
        &w.claim,
        0,
        NOW + 6 * DAY,
    ));
    let t = StewardChain::take_over(
        w.based.clone(),
        &w.ben.1,
        &w.claim,
        w.cosign.as_ref(),
        fresh_mailbox(),
        NOW + 7 * DAY,
        clock,
    )
    .unwrap()
    .1;
    // The 30 days count from 5 minutes after the claim, not from the co-signature.
    let cap = NOW + standby::AHEAD_MS + standby::MAX_LATE_MS;
    let (c, mut device) = (conn(), w.based.clone());
    assert_eq!(
        follow(&c, &mut device, t.clone(), cap).unwrap(),
        Followed::At(cap + WAIT_MS)
    );
    let (c, mut device) = (conn(), w.based.clone());
    assert_eq!(
        follow(&c, &mut device, t, cap + 1).unwrap(),
        Followed::Refused(standby::Refused::Expired)
    );
}

#[test]
fn naming_the_same_standby_again_doesnt_stand_against_a_co_signed_takeover() {
    let w = world();
    let (_, t) = takeover(&w);
    let again = old_steward(&w, at_1h, |sc| {
        let st = standby_statement(
            &w.ben.1,
            &w.based.space(),
            &w.ana.public(),
            0,
            NOW,
            NOW + DAY,
        )
        .unwrap();
        sc.set_standby(&w.ana, Some((w.ben.1.id(), st)), None)
            .unwrap();
    });
    let (a, _) = both_orders(&w, &again, &t);
    assert_eq!(a.steward(), w.ben.1.id());
    // Naming another device, or clearing the designation, does.
    let other = old_steward(&w, at_1h, |sc| {
        let st = standby_statement(
            &w.dee.1,
            &w.based.space(),
            &w.ana.public(),
            0,
            NOW,
            NOW + DAY,
        )
        .unwrap();
        sc.set_standby(&w.ana, Some((w.dee.1.id(), st)), None)
            .unwrap();
    });
    let (a, _) = both_orders(&w, &other, &t);
    assert_eq!(a.steward(), w.ana.id());
    let cleared = old_steward(&w, at_1h, |sc| {
        sc.set_standby(&w.ana, None, None).unwrap();
    });
    let (a, _) = both_orders(&w, &cleared, &t);
    assert_eq!(a.steward(), w.ana.id());
}

#[test]
fn a_handover_stands_against_an_offline_takeover_only() {
    // To the third owner where there is one, else to the standby itself, the only other
    // owner: either way the entry at the takeover's place tells who won.
    let handed = |w: &World| {
        let to = if w.cosign.is_some() {
            &w.dee.1
        } else {
            &w.ben.1
        };
        let sc = StewardChain::from_parts(w.based.clone(), &w.ana, at_1h).unwrap();
        let accepted = to.sign(&w.based.handover_accept_bytes(to.id()));
        sc.handover(&w.ana, to.id(), &accepted).unwrap().0
    };
    let at_place = |w: &World, c: &Chain| c.entries()[w.based.entries().len()].clone();
    // With reason `offline`, co-signed or not, the handover wins.
    for w in [world(), two_owners()] {
        let (_, t) = takeover(&w);
        let (a, _) = both_orders_of(&w, &handed(&w), &t);
        assert_ne!(at_place(&w, &a), t);
    }
    // With reason `lost`, co-signed or not, the takeover wins.
    for w in [world_with(Reason::Lost), two_owners_with(Reason::Lost)] {
        let (_, t) = takeover(&w);
        let (a, _) = both_orders_of(&w, &handed(&w), &t);
        assert_eq!(at_place(&w, &a), t);
    }
}

#[test]
fn a_takeover_branch_by_a_standby_the_winner_removed_isnt_kept() {
    let w = world();
    let (mut ben_sc, t) = takeover(&w);
    ben_sc
        .remove_member(&w.ben.1, w.cy.0, w.ben.1.id(), &[(w.cy.1.id(), 0)], None)
        .unwrap();
    let branch = ben_sc.chain().entries()[w.based.entries().len()..].to_vec();
    // The old steward removed Ben's device, and that won.
    let removed = old_steward(&w, at_1h, |sc| {
        sc.remove_device(&w.ana, w.ben.1.id(), w.ana.id(), 0, None)
            .unwrap();
    });
    let (c, mut device) = (conn(), removed.chain().clone());
    assert_eq!(followed(&c, &mut device, &t), Followed::Lost);
    let err = keep_losing_branch(&c, &mut device, &branch, after_wait());
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("removed or demoted")));
    assert!(held(&c, &device).unwrap().is_empty());
}

#[test]
fn without_a_co_signer_a_takeover_after_its_claim_ends_doesnt_race() {
    let w = two_owners();
    let (_, t) = takeover(&w);
    let back = old_steward(&w, at_1h, |sc| {
        sc.checkpoint(&w.ana, &Vector::default(), &[1; 32]).unwrap();
    });
    let c = conn();
    let mut device = w.based.clone();
    let read = standby::check(&device, &w.claim, None, NOW)
        .unwrap()
        .unwrap();
    standby::see(&c, &device, &read, NOW).unwrap();
    // The held entry is applied once the claim ends; the takeover then comes too late.
    let end = NOW + standby::MAX_AGE_MS + WAIT_MS;
    device.append(first_after(&w, &back)).unwrap();
    assert_eq!(
        follow(&c, &mut device, t.clone(), end + 1).unwrap(),
        Followed::Refused(standby::Refused::Expired)
    );
    assert_eq!(device.steward(), w.ana.id());
    // Nor is its branch kept from another device.
    let branch = vec![t];
    let err = keep_losing_branch(&c, &mut device, &branch, end + 1);
    assert!(matches!(err, Err(SyncError::Protocol(m)) if m.contains("could be taken over")));
}

#[test]
fn a_takeover_whose_claim_is_from_the_future_is_refused_not_awaited() {
    let w = world();
    let (_, t) = takeover(&w);
    let c = conn();
    let mut device = w.based.clone();
    // This device's clock is an hour behind the claim's date.
    assert_eq!(
        follow(&c, &mut device, t, NOW - HOUR).unwrap(),
        Followed::Refused(standby::Refused::FromTheFuture)
    );
}
