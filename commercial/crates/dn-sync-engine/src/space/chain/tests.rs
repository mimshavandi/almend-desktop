// SPDX-License-Identifier: Elastic-2.0
use super::*;
use dn_sync::change::GroupId;

const NOW: i64 = 1_800_000_000_000;

fn clock() -> i64 {
    NOW
}

fn mailbox(owner: &PublicIdentity) -> Mailbox {
    Mailbox::new("https://relay.example", owner).unwrap()
}

/// A new space with its steward's keys.
fn space() -> (DeviceKeys, StewardChain) {
    let steward = DeviceKeys::generate().unwrap();
    let sc = StewardChain::create(
        &steward,
        GroupId::random().unwrap(),
        DeviceKind::Desktop,
        mailbox(&steward.public()),
        "Ana",
        clock,
    )
    .unwrap();
    (steward, sc)
}

fn owner_of(chain: &Chain) -> MemberId {
    chain.device(chain.steward()).unwrap().member
}

/// Adds a member with one device of `kind`; returns the member and the device's keys.
fn add(
    sc: &mut StewardChain,
    steward: &DeviceKeys,
    role: Role,
    kind: DeviceKind,
) -> (MemberId, DeviceKeys) {
    let (member, _) = sc.add_member(steward, "Ben", role, None).unwrap();
    let dev = DeviceKeys::generate().unwrap();
    sc.add_device(
        steward,
        &dev.public(),
        kind,
        member,
        mailbox(&dev.public()),
        None,
    )
    .unwrap();
    (member, dev)
}

/// The next entry, signed by `by`, with the chain's place filled in.
fn next(chain: &Chain, by: &DeviceKeys, term: u64, event: Event) -> Entry {
    let n = chain.entries().len() as u64;
    sign(by, &chain.space(), n, Some(chain.head()), term, NOW, event).unwrap()
}

#[test]
fn every_entry_kind_is_written_read_back_and_stored() {
    let (steward, mut sc) = space();
    let (editor, editor_dev) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    sc.set_role(
        &steward,
        editor,
        Role::Viewer,
        &[(editor_dev.id(), 4)],
        None,
    )
    .unwrap();
    let (owner2, owner2_dev) = add(&mut sc, &steward, Role::Owner, DeviceKind::Node);
    let mut vector = Vector::default();
    vector.set(editor_dev.id(), 4);
    sc.checkpoint(&steward, &vector, &[7; 32]).unwrap();
    sc.rotate(&steward, None).unwrap();
    let phone = DeviceKeys::generate().unwrap();
    sc.add_device(
        &steward,
        &phone.public(),
        DeviceKind::Phone,
        owner2,
        mailbox(&phone.public()),
        None,
    )
    .unwrap();
    sc.remove_device(&steward, phone.id(), owner2_dev.id(), 0, None)
        .unwrap();
    sc.remove_member(
        &steward,
        editor,
        steward.id(),
        &[(editor_dev.id(), 9)],
        None,
    )
    .unwrap();
    let accepted = owner2_dev.sign(&sc.chain().handover_accept_bytes(owner2_dev.id()));
    let (chain, _) = sc.handover(&steward, owner2_dev.id(), &accepted).unwrap();

    let read = Chain::from_entries(chain.entries(), &steward.public()).unwrap();
    assert_eq!(read.steward(), owner2_dev.id());
    assert_eq!(read.term(), 1);
    assert_eq!(read.epoch(), 3);
    assert_eq!(read.steward_at(0), Some(steward.public()));
    assert_eq!(read.steward_at(1), Some(owner2_dev.public()));
    assert!(read.member(editor).unwrap().removed);
    assert_eq!(read.device(editor_dev.id()).unwrap().removed, Some(9));
    assert_eq!(read.device(phone.id()).unwrap().removed, Some(0));
    assert_eq!(read.member(owner2).unwrap().role, Role::Owner);
    let current: Vec<DeviceId> = read.current_devices().map(|(d, _)| d).collect();
    let mut want = vec![steward.id(), owner2_dev.id()];
    want.sort();
    assert_eq!(current, want);
    assert_eq!(read.head_pos(), read.entries().len() as u64 - 1);

    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(crate::space::MIGRATION).unwrap();
    conn.execute_batch(crate::space::takeover::MIGRATION)
        .unwrap();
    crate::space::save(&conn, &read).unwrap();
    crate::space::save(&conn, &read).unwrap();
    let loaded = crate::space::load(&conn, &read.space(), &steward.public())
        .unwrap()
        .unwrap();
    assert_eq!(loaded.entries(), read.entries());
    assert!(
        crate::space::load(&conn, &GroupId::random().unwrap(), &steward.public())
            .unwrap()
            .is_none()
    );
}

#[test]
fn a_chain_another_key_started_is_refused() {
    let (_, sc) = space();
    let other = DeviceKeys::generate().unwrap();
    assert!(matches!(
        Chain::from_entries(sc.chain().entries(), &other.public()),
        Err(SyncError::StewardMismatch)
    ));
}

#[test]
fn a_wrong_signature_link_position_term_or_space_is_refused() {
    let (steward, sc) = space();
    let chain = sc.chain();
    let event = || {
        Event::AddMember(AddMember {
            member: MemberId::random().unwrap().to_hex(),
            name: "Cy".into(),
            role: Role::Viewer,
            answers: None,
        })
    };
    let n = chain.entries().len() as u64;

    let mut bad_sig = next(chain, &steward, 0, event());
    bad_sig.signature[0] ^= 1;
    assert!(matches!(
        chain.clone().append(bad_sig),
        Err(SyncError::BadSignature)
    ));

    let other = DeviceKeys::generate().unwrap();
    assert!(matches!(
        chain.clone().append(next(chain, &other, 0, event())),
        Err(SyncError::BadSignature)
    ));

    let bad_link = sign(&steward, &chain.space(), n, Some([9; 32]), 0, NOW, event()).unwrap();
    assert!(matches!(
        chain.clone().append(bad_link),
        Err(SyncError::ForkedChain)
    ));

    let skipped = sign(
        &steward,
        &chain.space(),
        n + 1,
        Some(chain.head()),
        0,
        NOW,
        event(),
    )
    .unwrap();
    assert!(chain.clone().append(skipped).is_err());

    assert!(
        chain
            .clone()
            .append(next(chain, &steward, 1, event()))
            .is_err()
    );

    let elsewhere = GroupId::random().unwrap();
    let other_space = sign(&steward, &elsewhere, n, Some(chain.head()), 0, NOW, event()).unwrap();
    assert!(chain.clone().append(other_space).is_err());

    // The good one goes in, and twice is a no-op.
    let good = next(chain, &steward, 0, event());
    let mut c = chain.clone();
    c.append(good.clone()).unwrap();
    c.append(good).unwrap();
    assert_eq!(c.entries().len(), 2);
}

#[test]
fn two_steward_entries_at_one_place_stop_the_chain_and_junk_does_not() {
    let (steward, sc) = space();
    let chain = sc.chain();
    let add = |name: &str| {
        Event::AddMember(AddMember {
            member: MemberId::random().unwrap().to_hex(),
            name: name.into(),
            role: Role::Viewer,
            answers: None,
        })
    };
    let first = next(chain, &steward, 0, add("Cy"));
    let second = next(chain, &steward, 0, add("Di"));
    let mut c = chain.clone();
    c.append(first).unwrap();
    assert!(matches!(c.append(second), Err(SyncError::ForkedChain)));

    // Signed by someone else, or refused at that place: not a fork.
    let other = DeviceKeys::generate().unwrap();
    assert!(matches!(
        c.append(next(chain, &other, 0, add("Ed"))),
        Err(SyncError::BadSignature)
    ));
    let refused = next(
        chain,
        &steward,
        0,
        Event::SetRole(SetRole {
            member: MemberId::random().unwrap().to_hex(),
            role: Role::Editor,
            cutoffs: vec![],
            answers: None,
        }),
    );
    let err = c.append(refused).unwrap_err();
    assert!(!matches!(err, SyncError::ForkedChain), "{err:?}");

    // A second Create from the steward is a fork too.
    let (steward2, sc2) = space();
    let other_create = StewardChain::create(
        &steward2,
        sc2.chain().space(),
        DeviceKind::Desktop,
        mailbox(&steward2.public()),
        "Ana",
        clock,
    )
    .unwrap();
    let mut c2 = sc2.chain().clone();
    assert!(matches!(
        c2.append(other_create.chain().entries()[0].clone()),
        Err(SyncError::ForkedChain)
    ));
}

#[test]
fn the_steward_hands_over_before_its_member_is_removed_or_demoted() {
    let (steward, mut sc) = space();
    let owner = owner_of(sc.chain());
    assert!(
        sc.set_role(&steward, owner, Role::Editor, &[(steward.id(), 0)], None)
            .is_err()
    );
    assert!(
        sc.remove_member(&steward, owner, steward.id(), &[(steward.id(), 0)], None)
            .is_err()
    );
    assert!(
        sc.remove_device(&steward, steward.id(), steward.id(), 0, None)
            .is_err()
    );
    assert_eq!(sc.chain().entries().len(), 1);

    // After a handover the old steward's member is an owner like any other.
    let (_, new_dev) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let accepted = new_dev.sign(&sc.chain().handover_accept_bytes(new_dev.id()));
    let (chain, _) = sc.handover(&steward, new_dev.id(), &accepted).unwrap();
    assert!(StewardChain::from_parts(chain.clone(), &steward, clock).is_err());
    let mut sc = StewardChain::from_parts(chain, &new_dev, clock).unwrap();
    assert_eq!(*sc.key().bytes(), chain_key(&sc, &new_dev));
    sc.remove_member(&new_dev, owner, new_dev.id(), &[(steward.id(), 3)], None)
        .unwrap();
    assert!(sc.chain().member(owner).unwrap().removed);
}

#[test]
fn a_handover_needs_an_owners_desktop_or_node_that_agreed() {
    let (steward, mut sc) = space();
    let (_, editor_dev) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    let (owner2, owner_dev) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let phone = DeviceKeys::generate().unwrap();
    sc.add_device(
        &steward,
        &phone.public(),
        DeviceKind::Phone,
        owner2,
        mailbox(&phone.public()),
        None,
    )
    .unwrap();
    let chain = sc.chain().clone();
    let handover = |to: &DeviceKeys, accepted: [u8; 64]| {
        next(
            &chain,
            &steward,
            1,
            Event::Handover(Handover {
                to: to.id().to_hex(),
                based_on: b64::encode(&chain.head()),
                accepted: b64::encode(&accepted),
            }),
        )
    };
    let agree = |d: &DeviceKeys| d.sign(&chain.handover_accept_bytes(d.id()));

    assert!(
        chain
            .clone()
            .append(handover(&editor_dev, agree(&editor_dev)))
            .is_err()
    );
    assert!(
        chain
            .clone()
            .append(handover(&phone, agree(&phone)))
            .is_err()
    );
    // Signed by someone else than the target, or over another head.
    assert!(matches!(
        chain
            .clone()
            .append(handover(&owner_dev, agree(&editor_dev))),
        Err(SyncError::BadSignature)
    ));
    let stale = owner_dev.sign(&accept_bytes(&chain.space(), 1, &[0; 32], owner_dev.id()));
    assert!(chain.clone().append(handover(&owner_dev, stale)).is_err());
    // The term goes up by exactly one.
    let mut wrong_term = handover(&owner_dev, agree(&owner_dev));
    wrong_term = {
        let mut wire = read_wire(&wrong_term.bytes).unwrap();
        wire.term = 0;
        let mut bytes = ENTRY_PREFIX.to_vec();
        serde_json::to_writer(&mut bytes, &wire).unwrap();
        Entry {
            signature: steward.sign(&bytes),
            bytes,
        }
    };
    assert!(chain.clone().append(wrong_term).is_err());

    let mut c = chain.clone();
    c.append(handover(&owner_dev, agree(&owner_dev))).unwrap();
    assert_eq!(c.steward(), owner_dev.id());
    // The old steward signs nothing more; the new one does.
    let add = || {
        Event::AddMember(AddMember {
            member: MemberId::random().unwrap().to_hex(),
            name: "Cy".into(),
            role: Role::Viewer,
            answers: None,
        })
    };
    assert!(matches!(
        c.clone().append(next(&c, &steward, 1, add())),
        Err(SyncError::BadSignature)
    ));
    c.append(next(&c, &owner_dev, 1, add())).unwrap();
}

#[test]
fn a_removal_is_followed_by_a_rotation_that_covers_exactly_the_devices_left() {
    let (steward, mut sc) = space();
    let (_, dev) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    let (_, other) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    let mut chain = sc.chain().clone();
    chain
        .append(next(
            &chain,
            &steward,
            0,
            Event::RemoveDevice(RemoveDevice {
                device: dev.id().to_hex(),
                requested_by: steward.id().to_hex(),
                last_seq: 2,
                answers: None,
            }),
        ))
        .unwrap();
    let checkpoint = next(
        &chain,
        &steward,
        0,
        Event::Checkpoint(Checkpoint {
            vector: vec![],
            digest: b64::encode(&[0; 32]),
        }),
    );
    assert!(chain.clone().append(checkpoint).is_err());

    let key = GroupKey::generate(1).unwrap();
    let rotate = |to: &[&DeviceKeys]| {
        next(
            &chain,
            &steward,
            0,
            Event::Rotate(Rotate {
                epoch: 1,
                keys: to
                    .iter()
                    .map(|d| wrap(&chain.space(), &key, &d.public()).unwrap())
                    .collect(),
                answers: None,
            }),
        )
    };
    // The removed device included, one left out, or one twice: refused.
    assert!(
        chain
            .clone()
            .append(rotate(&[&steward, &dev, &other]))
            .is_err()
    );
    assert!(chain.clone().append(rotate(&[&steward])).is_err());
    assert!(
        chain
            .clone()
            .append(rotate(&[&steward, &other, &other]))
            .is_err()
    );
    chain.append(rotate(&[&steward, &other])).unwrap();
    assert_eq!(chain.epoch(), 1);
    assert!(chain.key_for(&dev, 1).is_err());
    assert_eq!(chain.key_for(&other, 1).unwrap().bytes(), key.bytes());
}

#[test]
fn a_new_device_gets_only_the_current_epochs_key() {
    let (steward, mut sc) = space();
    sc.rotate(&steward, None).unwrap();
    sc.rotate(&steward, None).unwrap();
    let (_, dev) = add(&mut sc, &steward, Role::Viewer, DeviceKind::Desktop);
    let chain = sc.chain();
    assert_eq!(chain.key_for(&dev, 2).unwrap().bytes(), sc.key().bytes());
    assert!(chain.key_for(&dev, 1).is_err());
    assert!(chain.key_for(&dev, 0).is_err());
    // The steward reads every epoch it was given.
    assert!(chain.key_for(&steward, 0).is_ok());
    assert!(chain.key_for(&steward, 1).is_ok());
}

#[test]
fn a_wrapped_key_opens_only_for_its_device_space_and_epoch() {
    let space = GroupId::random().unwrap();
    let dev = DeviceKeys::generate().unwrap();
    let other = DeviceKeys::generate().unwrap();
    let key = GroupKey::generate(4).unwrap();
    let w = wrap(&space, &key, &dev.public()).unwrap();
    assert_eq!(unwrap(&space, 4, &w, &dev).unwrap().bytes(), key.bytes());
    assert!(unwrap(&space, 3, &w, &dev).is_err());
    assert!(unwrap(&GroupId::random().unwrap(), 4, &w, &dev).is_err());
    assert!(unwrap(&space, 4, &w, &other).is_err());
    // Relabelled to the other device, it still doesn't open for it.
    let relabelled = Wrapped {
        device: other.id().to_hex(),
        ..w
    };
    assert!(unwrap(&space, 4, &relabelled, &other).is_err());
}

#[test]
fn a_device_and_a_member_id_are_used_once() {
    let (steward, mut sc) = space();
    let (member, dev) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    assert!(matches!(
        sc.add_device(
            &steward,
            &dev.public(),
            DeviceKind::Desktop,
            member,
            mailbox(&dev.public()),
            None
        ),
        Err(SyncError::AlreadyPaired)
    ));
    let chain = sc.chain().clone();
    let again = next(
        &chain,
        &steward,
        0,
        Event::AddMember(AddMember {
            member: member.to_hex(),
            name: "Ben".into(),
            role: Role::Editor,
            answers: None,
        }),
    );
    assert!(chain.clone().append(again).is_err());
    // Upper-case hex is another spelling of the same device: refused.
    let upper = next(
        &chain,
        &steward,
        0,
        Event::RemoveDevice(RemoveDevice {
            device: dev.id().to_hex().to_uppercase(),
            requested_by: steward.id().to_hex(),
            last_seq: 0,
            answers: None,
        }),
    );
    assert!(chain.clone().append(upper).is_err());
}

#[test]
fn cutoffs_cover_exactly_the_members_current_devices() {
    let (steward, mut sc) = space();
    let (member, dev) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    let second = DeviceKeys::generate().unwrap();
    sc.add_device(
        &steward,
        &second.public(),
        DeviceKind::Phone,
        member,
        mailbox(&second.public()),
        None,
    )
    .unwrap();
    assert!(
        sc.set_role(&steward, member, Role::Viewer, &[(dev.id(), 1)], None)
            .is_err()
    );
    assert!(
        sc.set_role(
            &steward,
            member,
            Role::Editor,
            &[(dev.id(), 1), (second.id(), 1)],
            None
        )
        .is_err(),
        "the same role again"
    );
    sc.set_role(
        &steward,
        member,
        Role::Viewer,
        &[(dev.id(), 1), (second.id(), 1)],
        None,
    )
    .unwrap();
}

#[test]
fn an_entry_travels_sealed_to_one_device_of_one_space() {
    let (steward, sc) = space();
    let space = sc.chain().space();
    let entry = &sc.chain().entries()[0];
    let dev = DeviceKeys::generate().unwrap();
    let sealed = seal_entry(&space, entry, &dev.public()).unwrap();
    assert_eq!(open_entry(&space, &dev, &sealed).unwrap(), *entry);
    assert!(open_entry(&GroupId::random().unwrap(), &dev, &sealed).is_err());
    assert!(open_entry(&space, &steward, &sealed).is_err());
}

#[test]
fn a_stored_chain_is_never_overwritten_by_another() {
    let (steward, mut sc) = space();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(crate::space::MIGRATION).unwrap();
    conn.execute_batch(crate::space::takeover::MIGRATION)
        .unwrap();
    let base = sc.chain().clone();
    sc.add_member(&steward, "Cy", Role::Viewer, None).unwrap();
    crate::space::save(&conn, sc.chain()).unwrap();
    let mut fork = base;
    fork.append(next(
        &fork,
        &steward,
        0,
        Event::AddMember(AddMember {
            member: MemberId::random().unwrap().to_hex(),
            name: "Di".into(),
            role: Role::Viewer,
            answers: None,
        }),
    ))
    .unwrap();
    assert!(matches!(
        crate::space::save(&conn, &fork),
        Err(SyncError::ForkedChain)
    ));
    assert!(matches!(
        crate::space::load(
            &conn,
            &sc.chain().space(),
            &DeviceKeys::generate().unwrap().public()
        ),
        Err(SyncError::StewardMismatch)
    ));
}

#[test]
fn an_old_place_is_signed_only_by_the_steward_of_its_term() {
    let (steward, mut sc) = space();
    let (_, new_dev) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let before = sc.chain().clone();
    let accepted = new_dev.sign(&before.handover_accept_bytes(new_dev.id()));
    let (chain, _) = sc.handover(&steward, new_dev.id(), &accepted).unwrap();
    let add_cy = || {
        Event::AddMember(AddMember {
            member: MemberId::random().unwrap().to_hex(),
            name: "Cy".into(),
            role: Role::Viewer,
            answers: None,
        })
    };
    // At the handover's own place: the new steward's entry is junk, the old one's a fork.
    let by_new = next(&before, &new_dev, 0, add_cy());
    assert!(matches!(
        chain.clone().append(by_new),
        Err(SyncError::BadSignature)
    ));
    let by_old = next(&before, &steward, 0, add_cy());
    assert!(matches!(
        chain.clone().append(by_old),
        Err(SyncError::ForkedChain)
    ));
}

#[test]
fn a_chain_is_read_in_order_once_each() {
    let (steward, mut sc) = space();
    sc.add_member(&steward, "Cy", Role::Viewer, None).unwrap();
    let e = sc.chain().entries();
    let repeated = [e[0].clone(), e[1].clone(), e[1].clone()];
    assert!(Chain::from_entries(&repeated, &steward.public()).is_err());
}

#[test]
fn saving_a_copy_behind_the_stored_chain_is_not_a_fork() {
    let (steward, mut sc) = space();
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(crate::space::MIGRATION).unwrap();
    conn.execute_batch(crate::space::takeover::MIGRATION)
        .unwrap();
    let behind = sc.chain().clone();
    sc.add_member(&steward, "Cy", Role::Viewer, None).unwrap();
    crate::space::save(&conn, sc.chain()).unwrap();
    let err = crate::space::save(&conn, &behind).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(_)), "{err:?}");
}

fn chain_key(sc: &StewardChain, me: &DeviceKeys) -> [u8; 32] {
    *sc.chain().key_for(me, sc.chain().epoch()).unwrap().bytes()
}

#[test]
fn entries_carry_signed_at_and_a_label_inside_the_signature() {
    let (_, sc) = space();
    let entry = &sc.chain().entries()[0];
    assert!(entry.bytes.starts_with(b"dn-space-entry v1\n"));
    assert_eq!(entry.signed_at().unwrap(), NOW);
    let mut unlabelled = entry.clone();
    unlabelled.bytes.drain(..ENTRY_PREFIX.len());
    assert!(unlabelled.event().is_err());
}

#[test]
fn a_takeover_by_a_device_never_named_is_refused_unchecked_and_append_never_follows_one() {
    let (steward, mut sc) = space();
    let (_, standby) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let chain = sc.chain().clone();
    let signed = SignedMessage {
        bytes: b64::encode(b"statement"),
        signature: b64::encode(&[0u8; 64]),
    };
    let takeover = Event::Takeover(Takeover {
        new_steward: standby.id().to_hex(),
        old_steward: steward.id().to_hex(),
        based_on: b64::encode(&chain.head()),
        standby_entry: b64::encode(&[1u8; 32]),
        claim: signed.clone(),
        cosign: None,
        request_mailbox: mailbox(&standby.public()),
    });
    let by_standby = next(&chain, &standby, 1, takeover.clone());
    assert_eq!(by_standby.event().unwrap(), takeover);
    // `append` never follows one, whatever it holds.
    let err = chain.clone().append(by_standby.clone()).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("24-hour wait")));
    // Only the backup owner that stands signs one: refused before any signature check.
    let err = chain.clone().append_entry(by_standby, true).unwrap_err();
    assert!(matches!(err, SyncError::Protocol(m) if m.contains("backup owner that stands")));
}

#[test]
fn a_dismissal_names_each_mark_once_with_a_short_reason() {
    let (steward, mut sc) = space();
    let mark = [3u8; 32];
    sc.dismiss_removal(&steward, &[mark], "superseded").unwrap();
    assert_eq!(
        sc.chain().dismissed_by(&mark).collect::<Vec<_>>(),
        [steward.id()]
    );
    // Named again, with others, it is skipped, and the others are dismissed.
    sc.dismiss_removal(&steward, &[mark, [6; 32]], "superseded")
        .unwrap();
    assert_eq!(
        sc.chain().dismissed_by(&mark).collect::<Vec<_>>(),
        [steward.id()]
    );
    assert_eq!(sc.chain().dismissed_by(&[6; 32]).count(), 1);
    // Twice in one entry is refused.
    assert!(
        sc.dismiss_removal(&steward, &[[5; 32], [5; 32]], "superseded")
            .is_err()
    );
    assert!(
        sc.dismiss_removal(&steward, &[[4; 32]], "Not Valid")
            .is_err()
    );
    assert!(sc.dismiss_removal(&steward, &[], "superseded").is_err());
    let reread = Chain::from_entries(sc.chain().entries(), &steward.public()).unwrap();
    assert_eq!(
        reread.dismissed_by(&mark).collect::<Vec<_>>(),
        [steward.id()]
    );
}

const DAY: i64 = 24 * 60 * 60 * 1000;

fn statement(sc: &StewardChain, by: &DeviceKeys) -> SignedMessage {
    let steward = sc.chain().steward_at(sc.chain().term()).unwrap();
    standby_statement(by, &sc.chain().space(), &steward, 0, NOW - 1, NOW + DAY).unwrap()
}

#[test]
fn the_steward_names_another_owners_desktop_that_agreed() {
    let (steward, mut sc) = space();
    let (ben, ben_desk) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let entry = sc
        .set_standby(
            &steward,
            Some((ben_desk.id(), statement(&sc, &ben_desk))),
            None,
        )
        .unwrap();
    assert_eq!(sc.chain().standby(), Some((ben_desk.id(), entry.hash())));
    // Read again from the entries alone.
    let reread = Chain::from_entries(sc.chain().entries(), &steward.public()).unwrap();
    assert_eq!(reread.standby(), Some((ben_desk.id(), entry.hash())));
    // Cleared.
    sc.set_standby(&steward, None, None).unwrap();
    assert_eq!(sc.chain().standby(), None);
    let _ = ben;
}

#[test]
fn who_can_be_the_backup_owner() {
    let (steward, mut sc) = space();
    let (_, phone) = add(&mut sc, &steward, Role::Owner, DeviceKind::Phone);
    let (_, editor) = add(&mut sc, &steward, Role::Editor, DeviceKind::Desktop);
    let own = DeviceKeys::generate().unwrap();
    let ana = owner_of(sc.chain());
    sc.add_device(
        &steward,
        &own.public(),
        DeviceKind::Desktop,
        ana,
        mailbox(&own.public()),
        None,
    )
    .unwrap();
    for d in [&phone, &editor, &own, &steward] {
        let st = statement(&sc, d);
        assert!(sc.set_standby(&steward, Some((d.id(), st)), None).is_err());
    }
    assert_eq!(sc.chain().standby(), None);
}

#[test]
fn a_standby_statement_must_be_the_standbys_for_this_steward_and_still_valid() {
    let (steward, mut sc) = space();
    let (_, ben) = add(&mut sc, &steward, Role::Owner, DeviceKind::Node);
    let (_, dee) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let space_id = sc.chain().space();
    let other = DeviceKeys::generate().unwrap();
    let cases = [
        // Signed by another device.
        statement(&sc, &dee),
        // For another steward.
        standby_statement(&ben, &space_id, &other.public(), 0, NOW - 1, NOW + DAY).unwrap(),
        // For another space.
        standby_statement(
            &ben,
            &GroupId([7; 16]),
            &steward.public(),
            0,
            NOW - 1,
            NOW + DAY,
        )
        .unwrap(),
        // For another term of the same steward.
        standby_statement(&ben, &space_id, &steward.public(), 1, NOW - 1, NOW + DAY).unwrap(),
        // Expired, not yet valid, or too long.
        standby_statement(&ben, &space_id, &steward.public(), 0, NOW - DAY, NOW - 1).unwrap(),
        standby_statement(&ben, &space_id, &steward.public(), 0, NOW + 1, NOW + DAY).unwrap(),
        standby_statement(
            &ben,
            &space_id,
            &steward.public(),
            0,
            NOW - 1,
            NOW + 8 * DAY,
        )
        .unwrap(),
    ];
    for st in cases {
        assert!(
            sc.set_standby(&steward, Some((ben.id(), st)), None)
                .is_err()
        );
    }
    // A statement without a standby, or a standby without one.
    let half = Event::SetStandby(SetStandby {
        standby: None,
        statement: Some(statement(&sc, &ben)),
        answers: None,
    });
    assert!(
        sc.chain()
            .clone()
            .append(next(sc.chain(), &steward, 0, half))
            .is_err()
    );
    let half = Event::SetStandby(SetStandby {
        standby: Some(ben.id().to_hex()),
        statement: None,
        answers: None,
    });
    assert!(
        sc.chain()
            .clone()
            .append(next(sc.chain(), &steward, 0, half))
            .is_err()
    );
    assert!(
        sc.set_standby(&steward, Some((ben.id(), statement(&sc, &ben))), None)
            .is_ok()
    );
}

#[test]
fn a_designation_is_void_once_its_device_or_member_goes_or_the_steward_changes() {
    let named = || {
        let (steward, mut sc) = space();
        let (ben, ben_desk) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
        sc.set_standby(
            &steward,
            Some((ben_desk.id(), statement(&sc, &ben_desk))),
            None,
        )
        .unwrap();
        assert!(sc.chain().standby().is_some());
        (steward, sc, ben, ben_desk)
    };
    let (steward, mut sc, _, desk) = named();
    sc.remove_device(&steward, desk.id(), steward.id(), 0, None)
        .unwrap();
    assert_eq!(sc.chain().standby(), None);

    let (steward, mut sc, ben, desk) = named();
    sc.remove_member(&steward, ben, steward.id(), &[(desk.id(), 0)], None)
        .unwrap();
    assert_eq!(sc.chain().standby(), None);

    let (steward, mut sc, ben, desk) = named();
    sc.set_role(&steward, ben, Role::Editor, &[(desk.id(), 0)], None)
        .unwrap();
    assert_eq!(sc.chain().standby(), None);
    // Made an owner again, it isn't named again by itself.
    sc.set_role(&steward, ben, Role::Owner, &[(desk.id(), 0)], None)
        .unwrap();
    assert_eq!(sc.chain().standby(), None);
}

#[test]
fn a_handover_voids_the_designation() {
    let (steward, mut sc) = space();
    let (_, ben) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    let (_, dee) = add(&mut sc, &steward, Role::Owner, DeviceKind::Desktop);
    sc.set_standby(&steward, Some((ben.id(), statement(&sc, &ben))), None)
        .unwrap();
    let accepted = dee.sign(&sc.chain().handover_accept_bytes(dee.id()));
    let (chain, _) = sc.handover(&steward, dee.id(), &accepted).unwrap();
    assert_eq!(chain.standby(), None);
}

#[test]
fn a_standby_stop_names_a_claim() {
    let (steward, mut sc) = space();
    sc.standby_stop(&steward, &[4; 32]).unwrap();
    let bad = Event::StandbyStop(StandbyStop { claim: "x".into() });
    assert!(
        sc.chain()
            .clone()
            .append(next(sc.chain(), &steward, 0, bad))
            .is_err()
    );
}
