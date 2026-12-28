// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::change::{SpaceChange, open, seal};
use crate::space::removal::{delivery_list, holds, withheld};
use crate::space::request::{self, Refused as Asked, Seen, check_marked};
use crate::space::verdict::Refused;
use crate::space::{Mailbox, StewardChain, removal};
use dn_sync::change::{Change, GroupId, Vector};
use dn_sync::devices::DeviceKind;
use dn_sync::envelope::GroupKey;
use dn_sync::hlc::Hlc;
use dn_sync::identity::{DeviceKeys, PublicIdentity};
use std::collections::BTreeMap;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

fn clock() -> i64 {
    NOW
}

fn mailbox(d: &PublicIdentity) -> Mailbox {
    Mailbox::new("https://relay.example", d).unwrap()
}

fn fresh_mailbox() -> Mailbox {
    mailbox(&DeviceKeys::generate().unwrap().public())
}

struct World {
    steward: DeviceKeys,
    sc: StewardChain,
    ben: (MemberId, DeviceKeys),
    dee: (MemberId, DeviceKeys),
    /// An editor with a desktop and a phone.
    cy: (MemberId, DeviceKeys, DeviceKeys),
    conn: rusqlite::Connection,
}

fn device(
    sc: &mut StewardChain,
    steward: &DeviceKeys,
    m: MemberId,
    kind: DeviceKind,
) -> DeviceKeys {
    let d = DeviceKeys::generate().unwrap();
    sc.add_device(steward, &d.public(), kind, m, mailbox(&d.public()), None)
        .unwrap();
    d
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
    sc.set_request_mailbox(&steward, fresh_mailbox()).unwrap();
    let mut member = |name, role, kinds: &[DeviceKind]| {
        let (m, _) = sc.add_member(&steward, name, role, None).unwrap();
        let ds: Vec<_> = kinds
            .iter()
            .map(|k| device(&mut sc, &steward, m, *k))
            .collect();
        (m, ds)
    };
    let (b, mut bd) = member("Ben", Role::Owner, &[DeviceKind::Desktop]);
    let (d, mut dd) = member("Dee", Role::Owner, &[DeviceKind::Desktop]);
    let (c, mut cd) = member(
        "Cy",
        Role::Editor,
        &[DeviceKind::Desktop, DeviceKind::Phone],
    );
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(MIGRATION).unwrap();
    conn.execute_batch(removal::MIGRATION).unwrap();
    conn.execute_batch(request::MIGRATION).unwrap();
    conn.execute_batch(crate::space::takeover::MIGRATION)
        .unwrap();
    let cy_phone = cd.pop().unwrap();
    World {
        steward,
        sc,
        ben: (b, bd.pop().unwrap()),
        dee: (d, dd.pop().unwrap()),
        cy: (c, cd.pop().unwrap(), cy_phone),
        conn,
    }
}

fn key(sc: &StewardChain) -> GroupKey {
    GroupKey::from_bytes(sc.key().epoch, sc.key().bytes())
}

/// `author`'s change `seq` holding `ops`, made under the chain at `head_pos`.
fn change(
    chain: &Chain,
    key: &GroupKey,
    author: &DeviceKeys,
    seq: u64,
    head_pos: u64,
    ops: Vec<Op>,
) -> Opened {
    let mut deps = Vector::default();
    deps.set(author.id(), seq - 1);
    let c = SpaceChange {
        change: Change {
            group: chain.space(),
            epoch: key.epoch,
            author: author.id(),
            seq,
            deps,
            hlc: Hlc::from_parts(1_000 + seq, 0),
            ops,
        },
        head: chain.hash_at(head_pos).unwrap(),
        head_pos,
    };
    open(&seal(&c, author, key).unwrap(), key).unwrap()
}

fn removal_request(chain: &Chain, by: &DeviceKeys, target: Target) -> SignedRequest {
    let ask = match target {
        Target::Member(m) => Ask::RemoveMember { member: m.to_hex() },
        Target::Device(d) => Ask::RemoveDevice { device: d.to_hex() },
    };
    request::sign(by, &chain.space(), ask, None, NOW, NOW + DAY).unwrap()
}

/// `by`'s change `seq` marking `target` removed, under the chain as it is.
fn mark(chain: &Chain, key: &GroupKey, by: &DeviceKeys, seq: u64, target: Target) -> Opened {
    let r = removal_request(chain, by, target);
    change(chain, key, by, seq, chain.head_pos(), vec![op(target, &r)])
}

fn edit(chain: &Chain, key: &GroupKey, by: &DeviceKeys, seq: u64, head_pos: u64) -> Opened {
    let op = Op::Put {
        collection: "project_file".into(),
        id: format!("f{seq}"),
        fields: BTreeMap::new(),
    };
    change(chain, key, by, seq, head_pos, vec![op])
}

fn request_of(o: &Opened) -> [u8; 32] {
    read(&o.change.change.ops[0])
        .unwrap()
        .unwrap()
        .request
        .hash()
}

#[test]
fn who_may_mark_whom() {
    let w = world();
    let chain = w.sc.chain();
    let k = key(&w.sc);
    let ana = chain.device(w.steward.id()).unwrap().member;
    let accepts = |by: &DeviceKeys, target| judge(chain, &mark(chain, &k, by, 1, target)).unwrap();
    // Owners mark any member but the steward's.
    assert_eq!(accepts(&w.ben.1, Target::Member(w.cy.0)), Verdict::Accept);
    assert_eq!(accepts(&w.ben.1, Target::Member(w.dee.0)), Verdict::Accept);
    assert!(matches!(
        accepts(&w.ben.1, Target::Member(ana)),
        Verdict::Refuse(Refused::BadOp(_))
    ));
    // Any member marks one of its own devices, but not the steward device or another's.
    assert_eq!(
        accepts(&w.cy.1, Target::Device(w.cy.2.id())),
        Verdict::Accept
    );
    assert!(matches!(
        accepts(&w.cy.1, Target::Device(w.ben.1.id())),
        Verdict::Refuse(Refused::BadOp(_))
    ));
    assert!(matches!(
        accepts(&w.ben.1, Target::Device(w.cy.2.id())),
        Verdict::Refuse(Refused::BadOp(_))
    ));
    assert!(matches!(
        accepts(&w.steward, Target::Device(w.steward.id())),
        Verdict::Refuse(Refused::BadOp(_))
    ));
    // An editor doesn't mark members.
    assert_eq!(
        accepts(&w.cy.1, Target::Member(w.dee.0)),
        Verdict::Refuse(Refused::NotAllowed {
            role: Role::Editor,
            needs: Role::Owner
        })
    );
}

#[test]
fn the_request_inside_must_be_the_authors_for_the_same_target() {
    let w = world();
    let chain = w.sc.chain();
    let k = key(&w.sc);
    let refused = |ops| {
        matches!(
            judge(
                chain,
                &change(chain, &k, &w.ben.1, 1, chain.head_pos(), ops)
            )
            .unwrap(),
            Verdict::Refuse(Refused::BadOp(_))
        )
    };
    // Another target than the request's.
    let r = removal_request(chain, &w.ben.1, Target::Member(w.cy.0));
    assert!(refused(vec![op(Target::Member(w.dee.0), &r)]));
    // Someone else's request.
    let theirs = removal_request(chain, &w.dee.1, Target::Member(w.cy.0));
    assert!(refused(vec![op(Target::Member(w.cy.0), &theirs)]));
    // Not a removal request.
    let rotate = request::sign(
        &w.ben.1,
        &chain.space(),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(refused(vec![op(Target::Member(w.cy.0), &rotate)]));
    // An id that isn't the request's hash.
    let Op::Append {
        collection, value, ..
    } = op(Target::Member(w.cy.0), &r)
    else {
        unreachable!()
    };
    assert!(refused(vec![Op::Append {
        collection,
        id: "x".into(),
        value
    }]));
}

#[test]
fn an_accepted_mark_stops_delivery_at_once_before_the_steward_answers() {
    let w = world();
    let chain = w.sc.chain();
    let k = key(&w.sc);
    let (cy_desk, cy_phone) = (w.cy.1.id(), w.cy.2.id());
    let m = mark(chain, &k, &w.ben.1, 1, Target::Member(w.cy.0));
    // A device other than the author: it hasn't asked for anything itself.
    assert_eq!(keep(&w.conn, chain, &m).unwrap(), 1);
    let out = withheld(&w.conn, chain).unwrap();
    assert_eq!(out, BTreeSet::from([cy_desk, cy_phone]));
    let to: BTreeSet<_> = delivery_list(chain, w.dee.1.id(), &out)
        .into_iter()
        .map(|(d, _)| d)
        .collect();
    assert!(!to.contains(&cy_desk) && !to.contains(&cy_phone));
    assert!(holds(&out, cy_desk));
    // Nothing changed in the chain.
    assert!(!chain.member(w.cy.0).unwrap().removed);
    assert_eq!(
        notice("Ben", "Cy", "Ana's laptop"),
        "Ben removed Cy. Waiting for Ana's laptop to confirm. This device has stopped sending Cy changes."
    );
    // A refused change keeps nothing.
    let bad = mark(chain, &k, &w.cy.1, 1, Target::Member(w.dee.0));
    assert_eq!(keep(&w.conn, chain, &bad).unwrap(), 0);
}

#[test]
fn a_mark_made_after_its_authors_cutoff_is_refused() {
    let mut w = world();
    let made_under = w.sc.chain().head_pos();
    let k = key(&w.sc);
    let before = w.sc.chain().clone();
    w.sc.set_role(
        &w.steward,
        w.ben.0,
        Role::Editor,
        &[(w.ben.1.id(), 4)],
        None,
    )
    .unwrap();
    let chain = w.sc.chain();
    let at = |seq| {
        let r = removal_request(&before, &w.ben.1, Target::Member(w.cy.0));
        change(
            chain,
            &k,
            &w.ben.1,
            seq,
            made_under,
            vec![op(Target::Member(w.cy.0), &r)],
        )
    };
    assert_eq!(judge(chain, &at(4)).unwrap(), Verdict::Accept);
    assert_eq!(
        judge(chain, &at(5)).unwrap(),
        Verdict::Refuse(Refused::NotAllowed {
            role: Role::Editor,
            needs: Role::Owner
        })
    );
}

#[test]
fn two_owners_marking_each_other_fail_closed() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let ben_marks_dee = mark(&chain, &k, &w.ben.1, 1, Target::Member(w.dee.0));
    let dee_marks_ben = mark(&chain, &k, &w.dee.1, 1, Target::Member(w.ben.0));
    keep(&w.conn, &chain, &ben_marks_dee).unwrap();
    keep(&w.conn, &chain, &dee_marks_ben).unwrap();
    // Both are cut off until the steward answers.
    assert_eq!(
        marked(&w.conn, &chain).unwrap(),
        BTreeSet::from([w.ben.1.id(), w.dee.1.id()])
    );

    // The steward applies the first valid removal...
    let seen = |_: DeviceId, _: &[u8; 16]| Ok(Seen::New);
    let c = check_marked(&chain, &ben_marks_dee, &request_of(&ben_marks_dee), seen)
        .unwrap()
        .unwrap();
    removal::answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(1),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    // ...then the second mark's request, from a member now removed, is refused, and dismissed.
    let after = w.sc.chain().clone();
    let second = check_marked(&after, &dee_marks_ben, &request_of(&dee_marks_ben), seen).unwrap();
    assert_eq!(second.unwrap_err().why, Asked::NotAMember);
    w.sc.dismiss_removal(&w.steward, &[request_of(&dee_marks_ben)], "not_a_member")
        .unwrap();
    let after = w.sc.chain();
    assert!(marked(&w.conn, after).unwrap().is_empty());
    assert_eq!(settle(&w.conn, after).unwrap(), 2);
}

#[test]
fn a_dismissal_lifts_the_hold_and_held_changes_are_judged_as_usual() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let m = mark(&chain, &k, &w.cy.1, 1, Target::Device(w.cy.2.id()));
    keep(&w.conn, &chain, &m).unwrap();
    assert!(holds(&withheld(&w.conn, &chain).unwrap(), w.cy.2.id()));
    let held = edit(&chain, &k, &w.cy.2, 1, chain.head_pos());
    w.sc.dismiss_removal(&w.steward, &[request_of(&m)], "superseded")
        .unwrap();
    let after = w.sc.chain();
    assert!(!holds(&withheld(&w.conn, after).unwrap(), w.cy.2.id()));
    assert_eq!(judge(after, &held).unwrap(), Verdict::Accept);
    assert_eq!(settle(&w.conn, after).unwrap(), 1);
}

#[test]
fn once_confirmed_the_cutoff_decides() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let phone = &w.cy.2;
    // Signed long ago: the steward applies a mark's request past its expiry.
    let r = request::sign(
        &w.cy.1,
        &chain.space(),
        Ask::RemoveDevice {
            device: phone.id().to_hex(),
        },
        None,
        NOW - 30 * DAY,
        NOW - 29 * DAY,
    )
    .unwrap();
    let m = change(
        &chain,
        &k,
        &w.cy.1,
        1,
        chain.head_pos(),
        vec![op(Target::Device(phone.id()), &r)],
    );
    keep(&w.conn, &chain, &m).unwrap();
    let seen = |_: DeviceId, _: &[u8; 16]| Ok(Seen::New);
    assert_eq!(
        request::check(&chain, &r, NOW, seen)
            .unwrap()
            .unwrap_err()
            .why,
        Asked::Expired
    );
    let c = check_marked(&chain, &m, &r.hash(), seen).unwrap().unwrap();
    removal::answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(2),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let after = w.sc.chain();
    assert!(after.answered(&r.hash()));
    assert!(marked(&w.conn, after).unwrap().is_empty());
    assert_eq!(settle(&w.conn, after).unwrap(), 1);
    let made_before = chain.head_pos();
    assert_eq!(
        judge(after, &edit(after, &k, phone, 2, made_before)).unwrap(),
        Verdict::Accept
    );
    assert_eq!(
        judge(after, &edit(after, &k, phone, 3, made_before)).unwrap(),
        Verdict::Refuse(Refused::NotAMember)
    );
    // `check_marked` takes only a request carried by an accepted mark.
    assert!(
        check_marked(
            after,
            &edit(after, &k, &w.cy.1, 2, after.head_pos()),
            &r.hash(),
            seen
        )
        .is_err()
    );
}

#[test]
fn a_mark_against_the_current_steward_is_not_acted_on() {
    let mut w = world();
    let k = key(&w.sc);
    let old = w.sc.chain().clone();
    // Under the old head, Dee marks Ben removed; then Ben's desktop becomes steward.
    let m = mark(&old, &k, &w.dee.1, 1, Target::Member(w.ben.0));
    let accepted = w
        .ben
        .1
        .sign(&w.sc.chain().handover_accept_bytes(w.ben.1.id()));
    let sc = StewardChain::from_parts(old.clone(), &w.steward, clock).unwrap();
    let (chain, _) = sc.handover(&w.steward, w.ben.1.id(), &accepted).unwrap();
    // The verdict stands: at its head, Ben wasn't the steward's member.
    assert_eq!(judge(&chain, &m).unwrap(), Verdict::Accept);
    keep(&w.conn, &chain, &m).unwrap();
    // But this device doesn't act on it, and a dismissal by Ben himself would end nothing.
    assert!(marked(&w.conn, &chain).unwrap().is_empty());
    let mut sc = StewardChain::from_parts(chain, &w.ben.1, clock).unwrap();
    sc.dismiss_removal(&w.ben.1, &[request_of(&m)], "invalid")
        .unwrap();
    assert_eq!(settle(&w.conn, sc.chain()).unwrap(), 0);
    let _ = &mut w.sc;
}

#[test]
fn a_mark_whose_request_could_never_be_applied_is_refused_whole() {
    let w = world();
    let chain = w.sc.chain();
    let k = key(&w.sc);
    let target = Target::Member(w.cy.0);
    let ask = Ask::RemoveMember {
        member: w.cy.0.to_hex(),
    };
    let too_long = request::sign(
        &w.ben.1,
        &chain.space(),
        ask.clone(),
        None,
        NOW,
        NOW + 8 * DAY,
    )
    .unwrap();
    let replacing =
        request::sign(&w.ben.1, &chain.space(), ask, Some([1; 16]), NOW, NOW + DAY).unwrap();
    for r in [too_long, replacing] {
        let m = change(
            chain,
            &k,
            &w.ben.1,
            1,
            chain.head_pos(),
            vec![op(target, &r)],
        );
        assert!(matches!(
            judge(chain, &m).unwrap(),
            Verdict::Refuse(Refused::BadOp(_))
        ));
    }
}

#[test]
fn a_mark_kept_under_its_authors_cutoff_still_holds() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let m = mark(&chain, &k, &w.ben.1, 1, Target::Member(w.cy.0));
    keep(&w.conn, &chain, &m).unwrap();
    // Ben is made an editor, but his change 1 falls under the cutoff.
    w.sc.set_role(
        &w.steward,
        w.ben.0,
        Role::Editor,
        &[(w.ben.1.id(), 1)],
        None,
    )
    .unwrap();
    assert!(
        marked(&w.conn, w.sc.chain())
            .unwrap()
            .contains(&w.cy.1.id())
    );
    // Cut off below it, the mark ends.
    let mut w2 = world();
    let chain = w2.sc.chain().clone();
    let k = key(&w2.sc);
    let m = mark(&chain, &k, &w2.ben.1, 1, Target::Member(w2.cy.0));
    keep(&w2.conn, &chain, &m).unwrap();
    w2.sc
        .set_role(
            &w2.steward,
            w2.ben.0,
            Role::Editor,
            &[(w2.ben.1.id(), 0)],
            None,
        )
        .unwrap();
    assert!(marked(&w2.conn, w2.sc.chain()).unwrap().is_empty());
    assert_eq!(settle(&w2.conn, w2.sc.chain()).unwrap(), 1);
}

#[test]
fn a_steward_cant_dismiss_a_mark_on_another_device_of_its_member_but_a_later_one_can() {
    let mut w = world();
    let k = key(&w.sc);
    let ana = w.sc.chain().device(w.steward.id()).unwrap().member;
    let laptop = device(&mut w.sc, &w.steward, ana, DeviceKind::Phone);
    let chain = w.sc.chain().clone();
    // The steward's member marks its own laptop; the steward device itself dismisses it.
    let m = mark(&chain, &k, &w.steward, 1, Target::Device(laptop.id()));
    assert_eq!(judge(&chain, &m).unwrap(), Verdict::Accept);
    keep(&w.conn, &chain, &m).unwrap();
    w.sc.dismiss_removal(&w.steward, &[request_of(&m)], "superseded")
        .unwrap();
    assert!(
        marked(&w.conn, w.sc.chain())
            .unwrap()
            .contains(&laptop.id())
    );
    // After a handover to Ben's desktop, the new steward's dismissal ends it.
    let accepted = w
        .ben
        .1
        .sign(&w.sc.chain().handover_accept_bytes(w.ben.1.id()));
    let (chain, _) = w.sc.handover(&w.steward, w.ben.1.id(), &accepted).unwrap();
    let mut sc = StewardChain::from_parts(chain, &w.ben.1, clock).unwrap();
    sc.dismiss_removal(&w.ben.1, &[request_of(&m)], "superseded")
        .unwrap();
    assert!(marked(&w.conn, sc.chain()).unwrap().is_empty());
}

#[test]
fn a_dismissal_ends_a_pending_removal_too() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let r = removal::ask(&w.conn, &chain, &w.ben.1, Target::Member(w.cy.0), NOW, DAY)
        .unwrap()
        .unwrap();
    assert!(
        removal::pending(&w.conn, &chain)
            .unwrap()
            .contains(&w.cy.1.id())
    );
    w.sc.dismiss_removal(&w.steward, &[r.hash()], "superseded")
        .unwrap();
    assert_eq!(removal::settle(&w.conn, w.sc.chain()).unwrap(), 1);
    assert!(removal::pending(&w.conn, w.sc.chain()).unwrap().is_empty());
}

#[test]
fn a_change_carries_eight_marks_at_most() {
    let w = world();
    let chain = w.sc.chain();
    let k = key(&w.sc);
    let target = Target::Device(w.cy.2.id());
    let ops = |n: usize| -> Vec<Op> {
        (0..n)
            .map(|_| op(target, &removal_request(chain, &w.cy.1, target)))
            .collect()
    };
    let eight = change(chain, &k, &w.cy.1, 1, chain.head_pos(), ops(MAX_PER_CHANGE));
    assert_eq!(judge(chain, &eight).unwrap(), Verdict::Accept);
    let nine = change(
        chain,
        &k,
        &w.cy.1,
        1,
        chain.head_pos(),
        ops(MAX_PER_CHANGE + 1),
    );
    assert!(matches!(
        judge(chain, &nine).unwrap(),
        Verdict::Refuse(Refused::BadOp(_))
    ));
    // Of the eight, one is kept: one live mark per author and target.
    assert_eq!(keep(&w.conn, chain, &eight).unwrap(), 1);
}

#[test]
fn a_later_mark_by_the_same_author_is_kept_once_the_first_ends() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let target = Target::Device(w.cy.2.id());
    let first = mark(&chain, &k, &w.cy.1, 1, target);
    let second = mark(&chain, &k, &w.cy.1, 2, target);
    assert_eq!(keep(&w.conn, &chain, &first).unwrap(), 1);
    assert_eq!(keep(&w.conn, &chain, &second).unwrap(), 0);
    // Another author's mark for the same target is kept.
    let by_owner = mark(&chain, &k, &w.ben.1, 1, Target::Member(w.cy.0));
    assert_eq!(keep(&w.conn, &chain, &by_owner).unwrap(), 1);
    w.sc.dismiss_removal(&w.steward, &[request_of(&first)], "superseded")
        .unwrap();
    let after = w.sc.chain().clone();
    assert_eq!(settle(&w.conn, &after).unwrap(), 1);
    assert_eq!(keep(&w.conn, &after, &second).unwrap(), 1);
}

#[test]
fn the_steward_cant_apply_a_mark_the_chain_has_ended() {
    let mut w = world();
    let k = key(&w.sc);
    let chain = w.sc.chain().clone();
    let m = mark(&chain, &k, &w.cy.1, 1, Target::Device(w.cy.2.id()));
    w.sc.dismiss_removal(&w.steward, &[request_of(&m)], "superseded")
        .unwrap();
    let seen = |_: DeviceId, _: &[u8; 16]| Ok(Seen::New);
    let refused = check_marked(w.sc.chain(), &m, &request_of(&m), seen)
        .unwrap()
        .unwrap_err();
    assert!(matches!(refused.why, Asked::Invalid(_)));
}
