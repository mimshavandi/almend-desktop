// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::Mailbox;
use crate::space::chain::StewardChain;
use crate::space::change::{SpaceChange, open, seal};
use dn_sync::change::{Change, GroupId, Vector};
use dn_sync::devices::DeviceKind;
use dn_sync::envelope::GroupKey;
use dn_sync::hlc::Hlc;
use dn_sync::identity::DeviceKeys;
use serde_json::json;
use std::collections::BTreeMap;

struct World {
    steward: DeviceKeys,
    sc: StewardChain,
    /// Editor, commenter and viewer: each a member with one desktop.
    editor: (MemberId, DeviceKeys),
    commenter: (MemberId, DeviceKeys),
    viewer: (MemberId, DeviceKeys),
}

fn clock() -> i64 {
    1_800_000_000_000
}

fn mailbox(d: &DeviceKeys) -> Mailbox {
    Mailbox::new("https://relay.example", &d.public()).unwrap()
}

fn member(sc: &mut StewardChain, steward: &DeviceKeys, role: Role) -> (MemberId, DeviceKeys) {
    let (m, _) = sc.add_member(steward, "Ben", role, None).unwrap();
    let d = DeviceKeys::generate().unwrap();
    sc.add_device(
        steward,
        &d.public(),
        DeviceKind::Desktop,
        m,
        mailbox(&d),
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
        mailbox(&steward),
        "Ana",
        clock,
    )
    .unwrap();
    let editor = member(&mut sc, &steward, Role::Editor);
    let commenter = member(&mut sc, &steward, Role::Commenter);
    let viewer = member(&mut sc, &steward, Role::Viewer);
    World {
        steward,
        sc,
        editor,
        commenter,
        viewer,
    }
}

/// `author`'s change `seq` made under the chain as it is, sealed and opened.
fn change(chain: &Chain, key: &GroupKey, author: &DeviceKeys, seq: u64, ops: Vec<Op>) -> Opened {
    made_at(chain, key, author, seq, ops, chain.head_pos())
}

fn made_at(
    chain: &Chain,
    key: &GroupKey,
    author: &DeviceKeys,
    seq: u64,
    ops: Vec<Op>,
    head_pos: u64,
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
        head: chain.hash_at(head_pos).unwrap_or([0; 32]),
        head_pos,
    };
    open(&seal(&c, author, key).unwrap(), key).unwrap()
}

fn put(collection: &str, id: &str, fields: serde_json::Value) -> Op {
    let fields: BTreeMap<String, serde_json::Value> =
        serde_json::from_value(fields).expect("an object");
    Op::Put {
        collection: collection.into(),
        id: id.into(),
        fields,
    }
}

fn append(collection: &str, id: &str) -> Op {
    Op::Append {
        collection: collection.into(),
        id: id.into(),
        value: json!({"text": "hi"}),
    }
}

fn purge(collection: &str, id: &str) -> Op {
    Op::Purge {
        collection: collection.into(),
        id: id.into(),
    }
}

#[test]
fn every_row_of_the_role_table_holds() {
    let w = world();
    let chain = w.sc.chain();
    let key = w.sc.key();
    let owner = (chain.device(w.steward.id()).unwrap().member, &w.steward);
    let authors: [(Role, MemberId, &DeviceKeys); 4] = [
        (Role::Owner, owner.0, owner.1),
        (Role::Editor, w.editor.0, &w.editor.1),
        (Role::Commenter, w.commenter.0, &w.commenter.1),
        (Role::Viewer, w.viewer.0, &w.viewer.1),
    ];
    let other = MemberId::random().unwrap().to_hex();
    let other_device = DeviceKeys::generate().unwrap().id().to_hex();
    for (role, member, dev) in authors {
        let mine = format!("{}/c1", member.to_hex());
        let theirs = format!("{other}/c1");
        let rows: Vec<(Op, Role)> = vec![
            (
                put("sync_vector", &dev.id().to_hex(), json!({"v": 1})),
                Role::Viewer,
            ),
            (append("comment", &mine), Role::Commenter),
            (
                put("comment", &mine, json!({"removed": true})),
                Role::Commenter,
            ),
            (
                put("project_file", "f1", json!({"name": "a"})),
                Role::Editor,
            ),
            (
                put("artifact", "a1", json!({"trashed": true})),
                Role::Editor,
            ),
            (put("definition", "d1", json!({"term": "x"})), Role::Editor),
            (append("artifact_version", "v1"), Role::Editor),
            (append("definition_version", "v1"), Role::Editor),
            (
                put("project", "p", json!({"instructions": "x"})),
                Role::Owner,
            ),
            (
                put("space_setting", "s", json!({"links": false})),
                Role::Owner,
            ),
            (
                put("comment", &theirs, json!({"removed": true})),
                Role::Owner,
            ),
            (purge("project_file", "f1"), Role::Owner),
            (purge("comment", &theirs), Role::Owner),
        ];
        for (op, least) in rows {
            let got = judge(chain, &change(chain, key, dev, 1, vec![op.clone()])).unwrap();
            if role >= least {
                assert_eq!(got, Verdict::Accept, "{role:?} {op:?}");
            } else {
                assert_eq!(
                    got,
                    Verdict::Refuse(Refused::NotAllowed { role, needs: least }),
                    "{role:?} {op:?}"
                );
            }
        }
        // What no role may do.
        for op in [
            put("sync_vector", &other_device, json!({})),
            append("comment", &theirs),
            append("comment", &format!("{}/", member.to_hex())),
            put("comment", &mine, json!({"text": "edited"})),
            put("chat", "c", json!({})),
            append("project", "p"),
            purge("sync_vector", &dev.id().to_hex()),
        ] {
            let got = judge(chain, &change(chain, key, dev, 1, vec![op.clone()])).unwrap();
            assert!(
                matches!(got, Verdict::Refuse(Refused::BadOp(_))),
                "{role:?} {op:?} {got:?}"
            );
        }
    }
}

#[test]
fn one_operation_the_role_doesnt_allow_refuses_the_whole_change() {
    let w = world();
    let chain = w.sc.chain();
    let ops = vec![
        put("project_file", "f1", json!({"name": "a"})),
        put("project", "p", json!({"instructions": "x"})),
    ];
    assert_eq!(
        judge(chain, &change(chain, w.sc.key(), &w.editor.1, 1, ops)).unwrap(),
        Verdict::Refuse(Refused::NotAllowed {
            role: Role::Editor,
            needs: Role::Owner
        })
    );
}

#[test]
fn a_promotion_doesnt_raise_a_change_made_before_it() {
    let mut w = world();
    let edit = || vec![put("project_file", "f1", json!({"name": "a"}))];
    let before = change(w.sc.chain(), w.sc.key(), &w.viewer.1, 1, edit());
    w.sc.set_role(
        &w.steward,
        w.viewer.0,
        Role::Editor,
        &[(w.viewer.1.id(), 0)],
        None,
    )
    .unwrap();
    let chain = w.sc.chain();
    assert!(matches!(
        judge(chain, &before).unwrap(),
        Verdict::Refuse(Refused::NotAllowed { .. })
    ));
    let after = change(chain, w.sc.key(), &w.viewer.1, 2, edit());
    assert_eq!(judge(chain, &after).unwrap(), Verdict::Accept);
}

#[test]
fn a_later_cutoff_below_a_changes_number_refuses_it_and_one_at_or_above_keeps_it() {
    let w = world();
    let edit = || vec![put("project_file", "f1", json!({"name": "a"}))];
    let made_under = w.sc.chain().head_pos();
    let c3 = change(w.sc.chain(), w.sc.key(), &w.editor.1, 3, edit());
    assert_eq!(judge(w.sc.chain(), &c3).unwrap(), Verdict::Accept);

    // Demoted with the cutoff below 3: refused, and named for undo.
    let mut below = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    below
        .set_role(
            &w.steward,
            w.editor.0,
            Role::Viewer,
            &[(w.editor.1.id(), 2)],
            None,
        )
        .unwrap();
    assert!(matches!(
        judge(below.chain(), &c3).unwrap(),
        Verdict::Refuse(Refused::NotAllowed { .. })
    ));
    assert!(
        below
            .chain()
            .cut_after(made_under)
            .contains(&w.editor.1.id())
    );

    // With the cutoff at 3: kept.
    let mut at = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    at.set_role(
        &w.steward,
        w.editor.0,
        Role::Viewer,
        &[(w.editor.1.id(), 3)],
        None,
    )
    .unwrap();
    assert_eq!(judge(at.chain(), &c3).unwrap(), Verdict::Accept);

    // Removed with the cutoff below 3: no role at all.
    let mut removed = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    removed
        .remove_member(
            &w.steward,
            w.editor.0,
            w.steward.id(),
            &[(w.editor.1.id(), 2)],
            None,
        )
        .unwrap();
    assert_eq!(
        judge(removed.chain(), &c3).unwrap(),
        Verdict::Refuse(Refused::NotAMember)
    );
    // Its change 2 still stands.
    let c2 = made_at(
        removed.chain(),
        w.sc.key(),
        &w.editor.1,
        2,
        edit(),
        made_under,
    );
    assert_eq!(judge(removed.chain(), &c2).unwrap(), Verdict::Accept);
}

#[test]
fn devices_reach_the_same_verdict_whichever_order_they_learn_things_in() {
    let w = world();
    let edit = || vec![put("project_file", "f1", json!({"name": "a"}))];
    let c = change(w.sc.chain(), w.sc.key(), &w.editor.1, 5, edit());
    let mut steward = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    let demotion = steward
        .set_role(
            &w.steward,
            w.editor.0,
            Role::Commenter,
            &[(w.editor.1.id(), 4)],
            None,
        )
        .unwrap();

    // A judges the change first, then learns of the demotion.
    let mut a = w.sc.chain().clone();
    let first = judge(&a, &c).unwrap();
    assert_eq!(first, Verdict::Accept);
    a.append(demotion.clone()).unwrap();
    let a_now = judge(&a, &c).unwrap();

    // B learns of the demotion first.
    let mut b = w.sc.chain().clone();
    b.append(demotion).unwrap();
    let b_now = judge(&b, &c).unwrap();

    assert_eq!(a_now, b_now);
    assert!(matches!(a_now, Verdict::Refuse(_)));
}

#[test]
fn a_change_made_under_a_head_the_device_lacks_is_held() {
    let mut w = world();
    let stale = w.sc.chain().clone();
    w.sc.add_member(&w.steward, "Cy", Role::Viewer, None)
        .unwrap();
    let c = change(
        w.sc.chain(),
        w.sc.key(),
        &w.editor.1,
        1,
        vec![put("project_file", "f1", json!({}))],
    );
    assert_eq!(judge(&stale, &c).unwrap(), Verdict::Hold);
    assert_eq!(judge(w.sc.chain(), &c).unwrap(), Verdict::Accept);
}

#[test]
fn a_head_the_author_cant_back_is_refused_and_one_it_can_is_a_fork() {
    let w = world();
    let chain = w.sc.chain();
    let key = w.sc.key();
    let pos = chain.head_pos();
    // The steward signed a different entry at `pos`, and the author built on it.
    let alternate = {
        let mut other = StewardChain::from_parts(
            Chain::from_entries(&chain.entries()[..pos as usize], &w.steward.public()).unwrap(),
            &w.steward,
            clock,
        )
        .unwrap();
        other
            .add_member(&w.steward, "Cy", Role::Viewer, None)
            .unwrap();
        other.chain().entries()[pos as usize].clone()
    };
    let mut c = change(chain, key, &w.editor.1, 1, vec![]);
    c.change.head = alternate.hash();
    let c = open(&seal(&c.change, &w.editor.1, key).unwrap(), key).unwrap();
    assert_eq!(judge(chain, &c).unwrap(), Verdict::HeadMismatch);

    assert!(matches!(
        backing(chain, &c, Some(&alternate)),
        Err(SyncError::ForkedChain)
    ));
    // Anything else: refused, counted against the author.
    // Not the entry asked for (another hash): still waiting.
    assert_eq!(
        backing(chain, &c, Some(&chain.entries()[pos as usize])).unwrap(),
        Verdict::HeadMismatch
    );
    let mut junk = alternate.clone();
    junk.signature[0] ^= 1;
    assert_eq!(
        backing(chain, &c, Some(&junk)).unwrap(),
        Verdict::HeadMismatch
    );
    // No answer (none yet, or the caller stopped waiting): still waiting, never refused.
    assert_eq!(backing(chain, &c, None).unwrap(), Verdict::HeadMismatch);
    let unbacked = Verdict::Refuse(Refused::UnbackedHead);

    // The author built on an entry the steward never signed: refused.
    let not_steward = Entry {
        signature: w.editor.1.sign(&alternate.bytes),
        bytes: alternate.bytes.clone(),
    };
    let mut on_junk = c.change.clone();
    on_junk.head = not_steward.hash();
    let on_junk = open(&seal(&on_junk, &w.editor.1, key).unwrap(), key).unwrap();
    assert_eq!(
        backing(chain, &on_junk, Some(&not_steward)).unwrap(),
        unbacked
    );

    // The entry it names can't be read, or claims another place: refused, not an error.
    let built_on = |claimed: &Entry| {
        let mut on = c.change.clone();
        on.head = claimed.hash();
        open(&seal(&on, &w.editor.1, key).unwrap(), key).unwrap()
    };
    let unreadable = Entry {
        bytes: b"not an entry".to_vec(),
        signature: [7; 64],
    };
    assert_eq!(
        backing(chain, &built_on(&unreadable), Some(&unreadable)).unwrap(),
        unbacked
    );
    let elsewhere = chain.entries()[1].clone();
    assert_eq!(
        backing(chain, &built_on(&elsewhere), Some(&elsewhere)).unwrap(),
        unbacked
    );

    // A change whose head matches, or that isn't the author's, gets what `judge` gives.
    let fine = change(chain, key, &w.editor.1, 1, vec![]);
    assert_eq!(backing(chain, &fine, None).unwrap(), Verdict::Accept);
    let mut forged = c.clone();
    forged.signature = w.viewer.1.sign(&forged.bytes);
    assert!(matches!(
        backing(chain, &forged, None),
        Err(SyncError::BadSignature)
    ));
    // The chain is untouched.
    assert_eq!(chain.head_pos(), pos);
}

#[test]
fn a_change_that_isnt_the_authors_is_never_counted_as_applied() {
    let w = world();
    let chain = w.sc.chain();
    let key = w.sc.key();
    let mut forged = change(chain, key, &w.editor.1, 1, vec![]);
    forged.signature = w.viewer.1.sign(&forged.bytes);
    assert!(matches!(
        judge(chain, &forged),
        Err(SyncError::BadSignature)
    ));

    // A held change from a known author is checked before it is held.
    let mut ahead = made_at(chain, key, &w.editor.1, 1, vec![], chain.head_pos());
    ahead.change.head_pos += 5;
    let mut ahead = open(&seal(&ahead.change, &w.editor.1, key).unwrap(), key).unwrap();
    assert_eq!(judge(chain, &ahead).unwrap(), Verdict::Hold);
    ahead.signature = w.viewer.1.sign(&ahead.bytes);
    assert!(matches!(judge(chain, &ahead), Err(SyncError::BadSignature)));

    // An author the chain doesn't know may be in entries it lacks: held, not refused.
    let stranger = DeviceKeys::generate().unwrap();
    let theirs = change(chain, key, &stranger, 1, vec![]);
    assert_eq!(judge(chain, &theirs).unwrap(), Verdict::HoldUnknownAuthor);
}

#[test]
fn a_device_claiming_a_head_from_before_it_joined_is_refused() {
    let mut w = world();
    let before = w.sc.chain().head_pos();
    let late = member(&mut w.sc, &w.steward, Role::Editor);
    let c = made_at(w.sc.chain(), w.sc.key(), &late.1, 1, vec![], before);
    assert_eq!(
        judge(w.sc.chain(), &c).unwrap(),
        Verdict::Refuse(Refused::NotAMember)
    );
}

#[test]
fn a_newer_epoch_in_the_clear_header_says_fetch_the_chain() {
    let mut w = world();
    let stale = w.sc.chain().clone();
    w.sc.rotate(&w.steward, None).unwrap();
    let c = SpaceChange {
        change: Change {
            group: stale.space(),
            epoch: 1,
            author: w.editor.1.id(),
            seq: 1,
            deps: {
                let mut v = Vector::default();
                v.set(w.editor.1.id(), 0);
                v
            },
            hlc: Hlc::from_parts(1, 0),
            ops: vec![],
        },
        head: w.sc.chain().head(),
        head_pos: w.sc.chain().head_pos(),
    };
    let env = seal(&c, &w.editor.1, w.sc.key()).unwrap();
    assert!(newer_epoch(&stale, &env).unwrap());
    assert!(!newer_epoch(w.sc.chain(), &env).unwrap());
    let elsewhere = {
        let mut other = c.clone();
        other.change.group = GroupId::random().unwrap();
        seal(&other, &w.editor.1, w.sc.key()).unwrap()
    };
    assert!(newer_epoch(&stale, &elsewhere).is_err());
}

#[test]
fn a_removed_device_keeps_its_changes_up_to_its_cutoff() {
    let w = world();
    let edit = || vec![put("project_file", "f1", json!({}))];
    let made_under = w.sc.chain().head_pos();
    let mut sc = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    sc.remove_device(&w.steward, w.editor.1.id(), w.steward.id(), 4, None)
        .unwrap();
    let chain = sc.chain();
    let key = w.sc.key();
    let at = |seq| made_at(chain, key, &w.editor.1, seq, edit(), made_under);
    assert_eq!(judge(chain, &at(4)).unwrap(), Verdict::Accept);
    assert_eq!(
        judge(chain, &at(5)).unwrap(),
        Verdict::Refuse(Refused::NotAMember)
    );
    assert!(chain.cut_after(made_under).contains(&w.editor.1.id()));
    // Made under a head that already holds the removal: no role, whatever the number.
    let after = made_at(chain, sc.key(), &w.editor.1, 1, edit(), chain.head_pos());
    assert_eq!(
        judge(chain, &after).unwrap(),
        Verdict::Refuse(Refused::NotAMember)
    );
}

#[test]
fn stacked_cutoffs_give_the_lowest_role_and_a_later_promotion_doesnt_lift_it() {
    let w = world();
    let made_under = w.sc.chain().head_pos();
    let mut sc = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    let id = w.editor.1.id();
    sc.set_role(&w.steward, w.editor.0, Role::Commenter, &[(id, 2)], None)
        .unwrap();
    sc.set_role(&w.steward, w.editor.0, Role::Viewer, &[(id, 6)], None)
        .unwrap();
    sc.set_role(&w.steward, w.editor.0, Role::Owner, &[(id, 8)], None)
        .unwrap();
    let chain = sc.chain();
    let comment = |seq: u64| {
        let op = append("comment", &format!("{}/c{seq}", w.editor.0.to_hex()));
        made_at(chain, w.sc.key(), &w.editor.1, seq, vec![op], made_under)
    };
    // Seq 1-2: editor; 3-6: commenter; 7 on: viewer, the promotion to owner notwithstanding.
    assert_eq!(judge(chain, &comment(2)).unwrap(), Verdict::Accept);
    assert_eq!(judge(chain, &comment(5)).unwrap(), Verdict::Accept);
    assert_eq!(
        judge(chain, &comment(9)).unwrap(),
        Verdict::Refuse(Refused::NotAllowed {
            role: Role::Viewer,
            needs: Role::Commenter
        })
    );
    // A change made under the promotion is judged as owner.
    let now = made_at(
        chain,
        sc.key(),
        &w.editor.1,
        9,
        vec![put("project", "p", json!({}))],
        chain.head_pos(),
    );
    assert_eq!(judge(chain, &now).unwrap(), Verdict::Accept);
}

#[test]
fn the_stewards_own_changes_and_those_after_a_handover_are_judged_like_any() {
    let mut w = world();
    let (_, dev2) = member(&mut w.sc, &w.steward, Role::Owner);
    let accepted = dev2.sign(&w.sc.chain().handover_accept_bytes(dev2.id()));
    let key = GroupKey::from_bytes(w.sc.key().epoch, w.sc.key().bytes());
    let (chain, _) = w.sc.handover(&w.steward, dev2.id(), &accepted).unwrap();
    let setting = || vec![put("space_setting", "s", json!({"links": false}))];
    assert_eq!(
        judge(&chain, &change(&chain, &key, &w.steward, 1, setting())).unwrap(),
        Verdict::Accept
    );
    assert_eq!(
        judge(&chain, &change(&chain, &key, &dev2, 1, setting())).unwrap(),
        Verdict::Accept
    );
    assert_eq!(
        judge(&chain, &change(&chain, &key, &w.viewer.1, 1, setting())).unwrap(),
        Verdict::Refuse(Refused::NotAllowed {
            role: Role::Viewer,
            needs: Role::Owner
        })
    );
}

#[test]
fn every_arrival_order_of_two_cutoffs_gives_one_verdict() {
    let w = world();
    let edit = || vec![put("project_file", "f1", json!({}))];
    let c = change(w.sc.chain(), w.sc.key(), &w.editor.1, 5, edit());
    let mut sc = StewardChain::from_parts(w.sc.chain().clone(), &w.steward, clock).unwrap();
    let id = w.editor.1.id();
    let first = sc
        .set_role(&w.steward, w.editor.0, Role::Commenter, &[(id, 7)], None)
        .unwrap();
    let second = sc
        .set_role(&w.steward, w.editor.0, Role::Viewer, &[(id, 3)], None)
        .unwrap();
    // Chain entries arrive in order; what varies is when the change arrives among them.
    let mut verdicts = Vec::new();
    for change_after in 0..=2 {
        let mut chain = w.sc.chain().clone();
        let mut seen = None;
        for (i, e) in [&first, &second].into_iter().enumerate() {
            if i == change_after {
                seen = Some(judge(&chain, &c).unwrap());
            }
            chain.append(e.clone()).unwrap();
        }
        let last = judge(&chain, &c).unwrap();
        // A verdict only ever moves from accepted to refused.
        if let Some(Verdict::Refuse(_)) = seen {
            assert!(matches!(last, Verdict::Refuse(_)));
        }
        verdicts.push(last);
    }
    assert!(verdicts.iter().all(|v| *v == verdicts[0]));
    assert!(matches!(
        verdicts[0],
        Verdict::Refuse(Refused::NotAllowed { .. })
    ));
}
