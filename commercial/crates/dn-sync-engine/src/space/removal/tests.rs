// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::change::{Opened, SpaceChange, open, seal};
use crate::space::request::{Refused, Seen, check};
use crate::space::verdict::{Refused as Judged, Verdict, judge};
use crate::space::{Role, request};
use dn_sync::change::{Change, GroupId, Op, Vector};
use dn_sync::devices::DeviceKind;
use dn_sync::envelope::GroupKey;
use dn_sync::hlc::Hlc;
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
    /// An owner with a desktop and a phone.
    owner2: (MemberId, DeviceKeys, DeviceKeys),
    editor: (MemberId, DeviceKeys),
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
    let (o, _) = sc.add_member(&steward, "Ben", Role::Owner, None).unwrap();
    let o_desk = device(&mut sc, &steward, o, DeviceKind::Desktop);
    let o_phone = device(&mut sc, &steward, o, DeviceKind::Phone);
    let (e, _) = sc.add_member(&steward, "Cy", Role::Editor, None).unwrap();
    let e_desk = device(&mut sc, &steward, e, DeviceKind::Desktop);
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(MIGRATION).unwrap();
    conn.execute_batch(request::MIGRATION).unwrap();
    World {
        steward,
        sc,
        owner2: (o, o_desk, o_phone),
        editor: (e, e_desk),
        conn,
    }
}

fn checked(chain: &Chain, r: &SignedRequest) -> std::result::Result<Checked, Refused> {
    check(chain, r, NOW, |_, _| Ok(Seen::New))
        .unwrap()
        .map_err(|e| e.why)
}

/// `author`'s change `seq`, editing a file, made under the chain at `head_pos`.
fn edit(chain: &Chain, key: &GroupKey, author: &DeviceKeys, seq: u64, head_pos: u64) -> Opened {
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
            ops: vec![Op::Put {
                collection: "project_file".into(),
                id: format!("f{seq}"),
                fields: BTreeMap::new(),
            }],
        },
        head: chain.hash_at(head_pos).unwrap(),
        head_pos,
    };
    open(&seal(&c, author, key).unwrap(), key).unwrap()
}

#[test]
fn a_removal_stops_delivery_at_the_requester_at_once_and_at_others_when_they_apply_it() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let o_desk = &w.owner2.1;
    let (e, e_desk) = (w.editor.0, &w.editor.1);

    // The owner asks to remove the editor: its own delivery stops at once.
    let r = ask(&w.conn, &chain, o_desk, Target::Member(e), NOW, DAY)
        .unwrap()
        .unwrap();
    let mine = pending(&w.conn, &chain).unwrap();
    assert_eq!(mine, BTreeSet::from([e_desk.id()]));
    let to =
        |list: Vec<(DeviceId, Mailbox)>| list.into_iter().map(|(d, _)| d).collect::<BTreeSet<_>>();
    assert!(!to(delivery_list(&chain, o_desk.id(), &mine)).contains(&e_desk.id()));
    assert!(holds(&mine, e_desk.id()));
    // Another device that hasn't heard of it still delivers to the editor.
    assert!(to(delivery_list(&chain, w.steward.id(), &BTreeSet::new())).contains(&e_desk.id()));

    // The steward confirms: removal, rotation and a new request mailbox, all together.
    let c = checked(&chain, &r).unwrap();
    let entries = answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(4),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    assert_eq!(entries.len(), 3);
    let after = w.sc.chain();
    assert!(after.answered(&r.hash()));
    assert!(!after.rekey_pending());

    // A device applying it stops delivering to the editor and rotates its mailbox.
    let applied = applied_since(after, w.steward.id(), chain.head_pos(), chain.epoch());
    assert_eq!(applied.removed, BTreeSet::from([e_desk.id()]));
    assert!(applied.rotated && applied.rotate_mailbox());
    assert!(!to(delivery_list(after, w.steward.id(), &BTreeSet::new())).contains(&e_desk.id()));
    assert!(
        sync_grantees(after, w.steward.id(), &BTreeSet::new())
            .iter()
            .all(|g| g.id() != e_desk.id())
    );
    assert_ne!(after.request_mailbox(), chain.request_mailbox());

    // The requester settles its pending removal once the chain has it.
    assert_eq!(settle(&w.conn, after).unwrap(), 1);
    assert!(pending(&w.conn, after).unwrap().is_empty());
}

#[test]
fn changes_up_to_the_last_seq_are_kept_and_after_it_refused() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let key = GroupKey::from_bytes(w.sc.key().epoch, w.sc.key().bytes());
    let e_desk = &w.editor.1;
    let r = ask(
        &w.conn,
        &chain,
        &w.steward,
        Target::Device(e_desk.id()),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(3),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let after = w.sc.chain();
    let made_before = chain.head_pos();
    assert_eq!(
        judge(after, &edit(after, &key, e_desk, 3, made_before)).unwrap(),
        Verdict::Accept
    );
    assert_eq!(
        judge(after, &edit(after, &key, e_desk, 4, made_before)).unwrap(),
        Verdict::Refuse(Judged::NotAMember)
    );
}

#[test]
fn the_rotation_leaves_out_the_removed_devices() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let (o_desk, o_phone) = (&w.owner2.1, &w.owner2.2);
    // The owner removes its own lost phone.
    let r = ask(
        &w.conn,
        &chain,
        o_desk,
        Target::Device(o_phone.id()),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(0),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let after = w.sc.chain();
    let epoch = after.epoch();
    assert_eq!(epoch, chain.epoch() + 1);
    assert!(after.key_for(o_phone, epoch).is_err());
    for d in [&w.steward, o_desk, &w.editor.1] {
        assert_eq!(after.key_for(d, epoch).unwrap().bytes(), w.sc.key().bytes());
    }
    assert!(!after.member(w.owner2.0).unwrap().removed);
}

#[test]
fn a_member_may_leave_but_the_last_owner_may_not() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let (e, e_desk) = (w.editor.0, &w.editor.1);
    let leave = ask(&w.conn, &chain, e_desk, Target::Member(e), NOW, DAY)
        .unwrap()
        .unwrap();
    let c = checked(&chain, &leave).unwrap();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(0),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    assert!(w.sc.chain().member(e).unwrap().removed);

    // The steward's member is the owner that is always there: it can't leave.
    let chain = w.sc.chain().clone();
    let me = chain.device(w.steward.id()).unwrap().member;
    assert!(matches!(
        ask(&w.conn, &chain, &w.steward, Target::Member(me), NOW, DAY).unwrap(),
        Err(Refused::Invalid(_))
    ));
    // Another owner can leave.
    let o = w.owner2.0;
    let r = ask(&w.conn, &chain, &w.owner2.1, Target::Member(o), NOW, DAY)
        .unwrap()
        .unwrap();
    assert!(checked(&chain, &r).is_ok());
}

#[test]
fn a_refused_removal_resumes_delivery() {
    let mut w = world();
    // The owner asks to remove the editor's desktop, and is then made an editor itself.
    let phone = w.editor.1.id();
    let r = ask(
        &w.conn,
        w.sc.chain(),
        &w.owner2.1,
        Target::Device(phone),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let o_devices = [(w.owner2.1.id(), 0), (w.owner2.2.id(), 0)];
    w.sc.set_role(&w.steward, w.owner2.0, Role::Editor, &o_devices, None)
        .unwrap();
    let chain = w.sc.chain();
    assert_eq!(checked(chain, &r), Err(Refused::NotAllowed));
    assert!(pending(&w.conn, chain).unwrap().contains(&phone));
    let refusal =
        request::refuse(&w.steward, &chain.space(), &r.hash(), &Refused::NotAllowed).unwrap();
    let read = request::read_refusal(chain, &refusal.bytes, &refusal.signature).unwrap();
    // A refusal of another request, or one that lets it succeed later, ends nothing.
    let other =
        request::refuse(&w.steward, &chain.space(), &[3; 32], &Refused::NotAllowed).unwrap();
    let other = request::read_refusal(chain, &other.bytes, &other.signature).unwrap();
    assert_eq!(drop_refused(&w.conn, &other).unwrap(), 0);
    for passing in [
        Refused::FromTheFuture,
        Refused::Expired,
        Refused::NotAMember,
        Refused::RekeyPending,
    ] {
        let early = request::refuse(&w.steward, &chain.space(), &r.hash(), &passing).unwrap();
        let early = request::read_refusal(chain, &early.bytes, &early.signature).unwrap();
        assert_eq!(drop_refused(&w.conn, &early).unwrap(), 0);
    }
    assert!(pending(&w.conn, chain).unwrap().contains(&phone));
    assert_eq!(drop_refused(&w.conn, &read).unwrap(), 1);
    assert!(pending(&w.conn, chain).unwrap().is_empty());
}

#[test]
fn the_steward_writes_all_three_entries_or_none() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let e_desk = &w.editor.1;
    let r = ask(
        &w.conn,
        &chain,
        &w.steward,
        Target::Device(e_desk.id()),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    // A request mailbox exists, so a new one is needed.
    assert!(answer(&mut w.sc, &w.steward, &c, |_| Some(0), None).is_err());
    // The old one again is refused by the chain, and everything is taken back.
    let old = chain.request_mailbox().cloned();
    assert!(answer(&mut w.sc, &w.steward, &c, |_| Some(0), old).is_err());
    assert_eq!(w.sc.chain().entries().len(), chain.entries().len());
    assert_eq!(w.sc.key().epoch, chain.epoch());
    assert!(!w.sc.chain().answered(&r.hash()));
    // Only removals are answered here.
    let rotate = request::sign(
        &w.steward,
        &chain.space(),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let c = checked(&chain, &rotate).unwrap();
    assert!(
        answer(
            &mut w.sc,
            &w.steward,
            &c,
            |_| Some(0),
            Some(fresh_mailbox())
        )
        .is_err()
    );
}

#[test]
fn asking_needs_a_current_target() {
    let w = world();
    let chain = w.sc.chain();
    let gone = DeviceId([9; 16]);
    assert!(ask(&w.conn, chain, &w.steward, Target::Device(gone), NOW, DAY).is_err());
    let nobody = Target::Member(MemberId([9; 16]));
    assert!(ask(&w.conn, chain, &w.steward, nobody, NOW, DAY).is_err());
    assert!(pending(&w.conn, chain).unwrap().is_empty());
    let r = ask(
        &w.conn,
        chain,
        &w.steward,
        Target::Device(w.editor.1.id()),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    assert_eq!(request::read(&r.bytes).unwrap().replaces, None);
}

#[test]
fn the_confirmation_counts_devices_that_havent_caught_up() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let e_desk = &w.editor.1;
    let r = ask(
        &w.conn,
        &chain,
        &w.steward,
        Target::Device(e_desk.id()),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(0),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let after = w.sc.chain();
    let answered_at = after.head_pos();
    let (o_desk, o_phone) = (w.owner2.1.id(), w.owner2.2.id());
    // The desktop made a change under the whole answer; the phone only under the removal,
    // before the `Rotate`, so it may still seal under the old key.
    let latest = |d: DeviceId| {
        (d == o_desk)
            .then_some(answered_at)
            .or((d == o_phone).then_some(chain.head_pos() + 1))
    };
    let n = not_caught_up(after, w.steward.id(), answered_at, latest);
    assert_eq!(n, 1);
    assert_eq!(
        confirmation("Cy", n, "Ana's laptop"),
        "Cy keeps everything they already have from this space. Devices stop sending them \
         changes as soon as they hear of this removal; 1 hasn't yet. The space is re-keyed \
         when Ana's laptop confirms."
    );
    assert!(confirmation("Cy", 0, "Ana's laptop").contains("; every device has."));
}

#[test]
fn a_device_the_member_gains_after_the_request_is_covered_too() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let e = w.editor.0;
    let r = ask(&w.conn, &chain, &w.owner2.1, Target::Member(e), NOW, DAY)
        .unwrap()
        .unwrap();
    // The editor adds a device before the steward answers.
    let late = device(&mut w.sc, &w.steward, e, DeviceKind::Phone);
    let now = w.sc.chain().clone();
    let mine = pending(&w.conn, &now).unwrap();
    assert_eq!(mine, BTreeSet::from([w.editor.1.id(), late.id()]));
    assert!(holds(&mine, late.id()));
    assert!(
        delivery_list(&now, w.owner2.1.id(), &mine)
            .iter()
            .all(|(d, _)| *d != late.id())
    );
    assert!(
        sync_grantees(&now, w.owner2.1.id(), &mine)
            .iter()
            .all(|g| g.id() != late.id())
    );
    // The steward's answer removes both, with a cutoff for each.
    let c = checked(&now, &r).unwrap();
    let key = GroupKey::from_bytes(w.sc.key().epoch, w.sc.key().bytes());
    let made_before = now.head_pos();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |d| Some(if d == late.id() { 1 } else { 2 }),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let after = w.sc.chain();
    for (dev, last) in [(&w.editor.1, 2), (&late, 1)] {
        assert_eq!(
            judge(after, &edit(after, &key, dev, last, made_before)).unwrap(),
            Verdict::Accept
        );
        assert_eq!(
            judge(after, &edit(after, &key, dev, last + 1, made_before)).unwrap(),
            Verdict::Refuse(Judged::NotAMember)
        );
        assert!(after.key_for(dev, after.epoch()).is_err());
    }
    assert!(
        request::grantees(after)
            .iter()
            .all(|g| g.id() != late.id() && g.id() != w.editor.1.id())
    );
    let applied = applied_since(after, w.steward.id(), made_before, now.epoch());
    assert_eq!(
        applied.removed,
        BTreeSet::from([w.editor.1.id(), late.id()])
    );
    assert_eq!(settle(&w.conn, after).unwrap(), 1);
}

#[test]
fn a_pending_removal_holds_past_its_expiry_until_asked_again_or_taken_back() {
    let w = world();
    let chain = w.sc.chain();
    let phone = w.owner2.2.id();
    let r = ask(&w.conn, chain, &w.owner2.1, Target::Device(phone), NOW, DAY)
        .unwrap()
        .unwrap();
    assert!(
        expired(&w.conn, &chain.space(), NOW + DAY)
            .unwrap()
            .is_empty()
    );
    let late = expired(&w.conn, &chain.space(), NOW + DAY + 1).unwrap();
    assert_eq!(late, vec![(r.hash(), Target::Device(phone))]);
    assert_eq!(settle(&w.conn, chain).unwrap(), 0);
    assert!(pending(&w.conn, chain).unwrap().contains(&phone));
    // Asked again: a new request in its place, never a gap.
    let r2 = ask_again(&w.conn, chain, &w.owner2.1, &r.hash(), NOW + DAY + 1, DAY).unwrap();
    assert_ne!(r.hash(), r2.hash());
    assert!(
        expired(&w.conn, &chain.space(), NOW + DAY + 1)
            .unwrap()
            .is_empty()
    );
    assert!(pending(&w.conn, chain).unwrap().contains(&phone));
    assert_eq!(cancel(&w.conn, &chain.space(), &r.hash()).unwrap(), 0);
    assert_eq!(cancel(&w.conn, &chain.space(), &r2.hash()).unwrap(), 1);
    assert!(pending(&w.conn, chain).unwrap().is_empty());
}

#[test]
fn asking_is_checked_here_first() {
    let w = world();
    let chain = w.sc.chain();
    let phone = w.owner2.2.id();
    // The editor may not remove the owner's phone.
    assert_eq!(
        ask(&w.conn, chain, &w.editor.1, Target::Device(phone), NOW, DAY).unwrap(),
        Err(Refused::NotAllowed)
    );
    // A request lives 7 days at most.
    let week = request::MAX_LIFETIME_MS;
    assert!(
        ask(
            &w.conn,
            chain,
            &w.owner2.1,
            Target::Device(phone),
            NOW,
            week + 1
        )
        .is_err()
    );
    assert!(ask(&w.conn, chain, &w.owner2.1, Target::Device(phone), NOW, 0).is_err());
    // One request per target.
    ask(
        &w.conn,
        chain,
        &w.owner2.1,
        Target::Device(phone),
        NOW,
        week,
    )
    .unwrap()
    .unwrap();
    assert!(matches!(
        ask(&w.conn, chain, &w.steward, Target::Device(phone), NOW, DAY).unwrap(),
        Err(Refused::Invalid(_))
    ));
    assert!(pending(&w.conn, chain).unwrap().contains(&phone));
}

#[test]
fn the_steward_checks_the_request_again_before_it_writes() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let r = ask(
        &w.conn,
        &chain,
        &w.owner2.1,
        Target::Member(w.editor.0),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    // The owner is made an editor between the check and the answer.
    let o_devices = [(w.owner2.1.id(), 0), (w.owner2.2.id(), 0)];
    w.sc.set_role(&w.steward, w.owner2.0, Role::Editor, &o_devices, None)
        .unwrap();
    let before = w.sc.chain().entries().len();
    let got = answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(0),
        Some(fresh_mailbox()),
    )
    .unwrap();
    assert_eq!(got, Err(Refused::NotAllowed));
    assert_eq!(w.sc.chain().entries().len(), before);
    assert!(!w.sc.chain().member(w.editor.0).unwrap().removed);
}

#[test]
fn two_requests_naming_one_device_each_keep_it_held() {
    let w = world();
    let chain = w.sc.chain();
    let (o, phone) = (w.owner2.0, w.owner2.2.id());
    let _by_device = ask(&w.conn, chain, &w.steward, Target::Device(phone), NOW, DAY)
        .unwrap()
        .unwrap();
    let by_member = ask(&w.conn, chain, &w.steward, Target::Member(o), NOW, DAY)
        .unwrap()
        .unwrap();
    let refused = request::refuse(
        &w.steward,
        &chain.space(),
        &by_member.hash(),
        &Refused::NotAllowed,
    )
    .unwrap();
    let refused = request::read_refusal(chain, &refused.bytes, &refused.signature).unwrap();
    drop_refused(&w.conn, &refused).unwrap();
    assert_eq!(pending(&w.conn, chain).unwrap(), BTreeSet::from([phone]));
}

#[test]
fn a_device_that_is_removed_itself_does_not_carry_on() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let e_desk = &w.editor.1;
    let r = ask(
        &w.conn,
        &chain,
        e_desk,
        Target::Member(w.editor.0),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(
        &mut w.sc,
        &w.steward,
        &c,
        |_| Some(0),
        Some(fresh_mailbox()),
    )
    .unwrap()
    .unwrap();
    let applied = applied_since(w.sc.chain(), e_desk.id(), chain.head_pos(), chain.epoch());
    assert!(applied.me_removed);
    assert!(!applied.rotate_mailbox());
}

#[test]
fn a_role_change_or_a_plain_rotation_removes_nobody() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let e_desk = w.editor.1.id();
    w.sc.set_role(&w.steward, w.editor.0, Role::Viewer, &[(e_desk, 3)], None)
        .unwrap();
    w.sc.rotate(&w.steward, None).unwrap();
    let applied = applied_since(
        w.sc.chain(),
        w.steward.id(),
        chain.head_pos(),
        chain.epoch(),
    );
    assert!(applied.removed.is_empty());
    assert!(applied.rotated);
    assert!(!applied.rotate_mailbox());
}

#[test]
fn a_device_the_steward_never_heard_from_is_cut_off_at_0() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let r = ask(
        &w.conn,
        &chain,
        &w.steward,
        Target::Member(w.owner2.0),
        NOW,
        DAY,
    )
    .unwrap()
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    let key = GroupKey::from_bytes(w.sc.key().epoch, w.sc.key().bytes());
    let phone = &w.owner2.2;
    // The phone never sent the steward anything.
    let heard = |d: DeviceId| (d != phone.id()).then_some(1);
    answer(&mut w.sc, &w.steward, &c, heard, Some(fresh_mailbox()))
        .unwrap()
        .unwrap();
    let after = w.sc.chain();
    assert!(after.member(w.owner2.0).unwrap().removed);
    assert_eq!(
        judge(after, &edit(after, &key, phone, 1, chain.head_pos())).unwrap(),
        Verdict::Refuse(Judged::NotAMember)
    );
}
