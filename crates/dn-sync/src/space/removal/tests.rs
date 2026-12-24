use super::*;
use crate::change::{Change, GroupId, Op, Vector};
use crate::devices::DeviceKind;
use crate::envelope::GroupKey;
use crate::hlc::Hlc;
use crate::space::change::{Opened, SpaceChange, open, seal};
use crate::space::request::{Refused, Seen, check};
use crate::space::verdict::{Refused as Judged, Verdict, judge};
use crate::space::{Role, request};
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
    let r = ask(&w.conn, &chain, o_desk, Target::Member(e), NOW, NOW + DAY).unwrap();
    let mine = pending(&w.conn, &chain.space()).unwrap();
    assert_eq!(mine, BTreeSet::from([e_desk.id()]));
    let to =
        |list: Vec<(DeviceId, Mailbox)>| list.into_iter().map(|(d, _)| d).collect::<BTreeSet<_>>();
    assert!(!to(delivery_list(&chain, o_desk.id(), &mine)).contains(&e_desk.id()));
    assert!(holds(&mine, &chain, e_desk.id()));
    // Another device that hasn't heard of it still delivers to the editor.
    assert!(to(delivery_list(&chain, w.steward.id(), &BTreeSet::new())).contains(&e_desk.id()));

    // The steward confirms: removal, rotation and a new request mailbox, all together.
    let c = checked(&chain, &r).unwrap();
    let entries = answer(&mut w.sc, &w.steward, &c, |_| 4, Some(fresh_mailbox())).unwrap();
    assert_eq!(entries.len(), 3);
    let after = w.sc.chain();
    assert!(after.answered(&r.hash()));
    assert!(!after.rekey_pending());

    // A device applying it stops delivering to the editor and rotates its mailbox.
    let applied = applied_since(after, chain.head_pos(), chain.epoch());
    assert_eq!(applied.removed, BTreeSet::from([e_desk.id()]));
    assert!(applied.rotated && applied.rotate_mailbox());
    assert!(!to(delivery_list(after, w.steward.id(), &BTreeSet::new())).contains(&e_desk.id()));
    assert!(
        sync_grantees(after, w.steward.id())
            .iter()
            .all(|g| g.id() != e_desk.id())
    );
    assert_ne!(after.request_mailbox(), chain.request_mailbox());

    // The requester settles its pending removal once the chain has it.
    assert_eq!(settle(&w.conn, after).unwrap(), 1);
    assert!(pending(&w.conn, &after.space()).unwrap().is_empty());
    assert!(!holds(&BTreeSet::from([e_desk.id()]), after, e_desk.id()));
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
        NOW + DAY,
    )
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(&mut w.sc, &w.steward, &c, |_| 3, Some(fresh_mailbox())).unwrap();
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
        NOW + DAY,
    )
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(&mut w.sc, &w.steward, &c, |_| 0, Some(fresh_mailbox())).unwrap();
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
    let leave = ask(&w.conn, &chain, e_desk, Target::Member(e), NOW, NOW + DAY).unwrap();
    let c = checked(&chain, &leave).unwrap();
    answer(&mut w.sc, &w.steward, &c, |_| 0, Some(fresh_mailbox())).unwrap();
    assert!(w.sc.chain().member(e).unwrap().removed);

    // The steward's member is the owner that is always there: it can't leave.
    let chain = w.sc.chain().clone();
    let me = chain.device(w.steward.id()).unwrap().member;
    let r = ask(
        &w.conn,
        &chain,
        &w.steward,
        Target::Member(me),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(matches!(checked(&chain, &r), Err(Refused::Invalid(_))));
    // Another owner can leave.
    let o = w.owner2.0;
    let r = ask(
        &w.conn,
        &chain,
        &w.owner2.1,
        Target::Member(o),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(checked(&chain, &r).is_ok());
}

#[test]
fn a_refused_removal_resumes_delivery() {
    let w = world();
    let chain = w.sc.chain();
    // The editor may not remove the owner's phone; it asked anyway.
    let phone = w.owner2.2.id();
    let r = ask(
        &w.conn,
        chain,
        &w.editor.1,
        Target::Device(phone),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert_eq!(checked(chain, &r), Err(Refused::NotAllowed));
    assert!(pending(&w.conn, &chain.space()).unwrap().contains(&phone));
    let refusal =
        request::refuse(&w.steward, &chain.space(), &r.hash(), &Refused::NotAllowed).unwrap();
    let read = request::read_refusal(chain, &refusal.bytes, &refusal.signature).unwrap();
    assert_eq!(
        drop_refused(&w.conn, &chain.space(), &read.request).unwrap(),
        1
    );
    assert!(pending(&w.conn, &chain.space()).unwrap().is_empty());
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
        NOW + DAY,
    )
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    // A request mailbox exists, so a new one is needed.
    assert!(answer(&mut w.sc, &w.steward, &c, |_| 0, None).is_err());
    // The old one again is refused by the chain, and everything is taken back.
    let old = chain.request_mailbox().cloned();
    assert!(answer(&mut w.sc, &w.steward, &c, |_| 0, old).is_err());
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
    assert!(answer(&mut w.sc, &w.steward, &c, |_| 0, Some(fresh_mailbox())).is_err());
}

#[test]
fn asking_needs_a_current_target() {
    let w = world();
    let chain = w.sc.chain();
    let gone = DeviceId([9; 16]);
    assert!(
        ask(
            &w.conn,
            chain,
            &w.steward,
            Target::Device(gone),
            NOW,
            NOW + DAY
        )
        .is_err()
    );
    let nobody = Target::Member(MemberId([9; 16]));
    assert!(ask(&w.conn, chain, &w.steward, nobody, NOW, NOW + DAY).is_err());
    assert!(pending(&w.conn, &chain.space()).unwrap().is_empty());
    let r = ask(
        &w.conn,
        chain,
        &w.steward,
        Target::Device(w.editor.1.id()),
        NOW,
        NOW + DAY,
    )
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
        NOW + DAY,
    )
    .unwrap();
    let c = checked(&chain, &r).unwrap();
    answer(&mut w.sc, &w.steward, &c, |_| 0, Some(fresh_mailbox())).unwrap();
    let after = w.sc.chain();
    let removal_pos = chain.head_pos() + 1;
    let o_desk = w.owner2.1.id();
    // The owner's desktop made a change under the removal; its phone hasn't been heard from.
    let latest = |d: DeviceId| (d == o_desk).then_some(after.head_pos());
    let n = not_caught_up(after, w.steward.id(), removal_pos, latest);
    assert_eq!(n, 1);
    assert_eq!(
        confirmation("Cy", n),
        "Cy keeps everything they already have from this space. They won't get changes made \
         after every member's device has caught up. 1 device hasn't caught up yet."
    );
    assert!(confirmation("Cy", 0).ends_with("0 devices haven't caught up yet."));
}
