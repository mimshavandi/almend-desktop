// SPDX-License-Identifier: Elastic-2.0
use super::*;
use crate::space::StewardChain;
use dn_sync::change::GroupId;
use dn_sync::devices::DeviceKind;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 24 * 60 * 60 * 1000;

struct World {
    steward: DeviceKeys,
    sc: StewardChain,
    owner2: (MemberId, DeviceKeys),
    viewer: (MemberId, DeviceKeys),
}

fn mailbox(d: &PublicIdentity) -> Mailbox {
    Mailbox::new("https://relay.example", d).unwrap()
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
        || NOW,
    )
    .unwrap();
    let owner2 = member(&mut sc, &steward, Role::Owner);
    let viewer = member(&mut sc, &steward, Role::Viewer);
    World {
        steward,
        sc,
        owner2,
        viewer,
    }
}

fn ask(by: &DeviceKeys, chain: &Chain, a: Ask) -> SignedRequest {
    sign(by, &chain.space(), a, None, NOW, NOW + DAY).unwrap()
}

fn never_seen(_: DeviceId, _: &[u8; 16]) -> Result<Seen> {
    Ok(Seen::New)
}

fn verdict(chain: &Chain, r: &SignedRequest) -> std::result::Result<Checked, Refused> {
    check(chain, r, NOW, never_seen).unwrap().map_err(|e| e.why)
}

fn new_device_ask() -> Ask {
    let d = DeviceKeys::generate().unwrap().public();
    Ask::AddDevice {
        keys: b64::encode(&d.to_bytes()),
        device_kind: "phone".into(),
        mailbox: mailbox(&d),
    }
}

#[test]
fn a_request_reads_back_as_signed() {
    let w = world();
    let chain = w.sc.chain();
    let r = sign(
        &w.viewer.1,
        &chain.space(),
        Ask::Rotate {},
        Some([4; 16]),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(r.bytes.starts_with(b"dn-space-request v1\n"));
    let read = read(&r.bytes).unwrap();
    assert_eq!(read.signer, w.viewer.1.id());
    assert_eq!(read.replaces, Some([4; 16]));
    assert_eq!(read.ask, Ask::Rotate {});
    w.viewer
        .1
        .public()
        .verify_strict(&r.bytes, &r.signature)
        .unwrap();
}

#[test]
fn a_request_in_any_other_form_is_malformed() {
    let w = world();
    let r = ask(&w.viewer.1, w.sc.chain(), Ask::Rotate {});
    let text = String::from_utf8(r.bytes.clone()).unwrap();
    let signer = w.viewer.1.id().to_hex();
    for bad in [
        text.replace("dn-space-request v1\n", "dn-space-request v2\n"),
        text.replace("{", "{ "),
        text.replacen("{", "{\"extra\":1,", 1),
        text.replace(",\"replaces\":null", ""),
        text.replace(
            "\"kind\":\"rotate\"",
            "\"kind\":\"rotate\",\"member\":\"x\"",
        ),
        text.replace(&signer, &signer.to_uppercase()),
        format!("{text}{}", " ".repeat(MAX_REQUEST)),
    ] {
        assert!(read(bad.as_bytes()).is_err(), "{bad}");
    }
}

#[test]
fn the_steward_checks_the_envelope_in_order() {
    let mut w = world();
    let chain = w.sc.chain().clone();
    let space = chain.space();
    let by = &w.viewer.1;

    let elsewhere = sign(
        by,
        &GroupId::random().unwrap(),
        Ask::Rotate {},
        None,
        NOW,
        NOW + DAY,
    );
    assert_eq!(
        verdict(&chain, &elsewhere.unwrap()),
        Err(Refused::OtherSpace)
    );

    let stranger = DeviceKeys::generate().unwrap();
    assert_eq!(
        verdict(&chain, &ask(&stranger, &chain, Ask::Rotate {})),
        Err(Refused::NotAMember)
    );

    let mut forged = ask(by, &chain, Ask::Rotate {});
    forged.signature = w.owner2.1.sign(&forged.bytes);
    assert_eq!(verdict(&chain, &forged), Err(Refused::BadSignature));

    let too_long = sign(by, &space, Ask::Rotate {}, None, NOW, NOW + 8 * DAY).unwrap();
    assert!(matches!(
        verdict(&chain, &too_long),
        Err(Refused::Malformed(_))
    ));
    let backwards = sign(by, &space, Ask::Rotate {}, None, NOW, NOW).unwrap();
    assert!(matches!(
        verdict(&chain, &backwards),
        Err(Refused::Malformed(_))
    ));

    let late = sign(by, &space, Ask::Rotate {}, None, NOW - 2 * DAY, NOW - DAY).unwrap();
    assert_eq!(verdict(&chain, &late), Err(Refused::Expired));
    let early = sign(by, &space, Ask::Rotate {}, None, NOW + DAY, NOW + 2 * DAY).unwrap();
    assert_eq!(verdict(&chain, &early), Err(Refused::FromTheFuture));

    let leave = Ask::RemoveMember {
        member: w.viewer.0.to_hex(),
    };
    let r = ask(by, &chain, leave);
    assert_eq!(
        verdict_with(&chain, &r, Seen::Applied),
        Err(Refused::Replayed)
    );

    // Answered: the same request again is refused, and the steward's chain says why.
    let checked = verdict(&chain, &r).unwrap();
    w.sc.remove_member(
        &w.steward,
        w.viewer.0,
        by.id(),
        &[(by.id(), 0)],
        Some(checked.answer),
    )
    .unwrap();
    // The viewer is gone now, so ask as an owner to see the answered check.
    let r2 = ask(&w.owner2.1, &chain, Ask::Rotate {});
    let checked = verdict(&chain, &r2).unwrap();
    w.sc.rotate(&w.steward, Some(checked.answer)).unwrap();
    assert_eq!(verdict(w.sc.chain(), &r2), Err(Refused::AlreadyAnswered));
}

#[test]
fn replaces_names_the_nonce_last_applied_for_that_kind_and_target() {
    let mut w = world();
    let promote = |role| Ask::SetRole {
        member: w.viewer.0.to_hex(),
        role,
    };
    let first = ask(&w.owner2.1, w.sc.chain(), promote(Role::Editor));
    let checked = verdict(w.sc.chain(), &first).unwrap();
    let nonce = checked.request.nonce;
    w.sc.set_role(
        &w.steward,
        w.viewer.0,
        Role::Editor,
        &[(w.viewer.1.id(), 0)],
        Some(checked.answer),
    )
    .unwrap();
    let chain = w.sc.chain();
    assert_eq!(
        chain.applied_nonce("set_role", &w.viewer.0.to_hex()),
        Some(nonce)
    );

    // A second request that was shown nothing, or an older nonce, is superseded.
    let stale = ask(&w.steward, chain, promote(Role::Commenter));
    assert_eq!(verdict(chain, &stale), Err(Refused::Superseded));
    let wrong = sign(
        &w.steward,
        &chain.space(),
        promote(Role::Commenter),
        Some([9; 16]),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert_eq!(verdict(chain, &wrong), Err(Refused::Superseded));
    let right = sign(
        &w.steward,
        &chain.space(),
        promote(Role::Commenter),
        Some(nonce),
        NOW,
        NOW + DAY,
    )
    .unwrap();
    assert!(verdict(chain, &right).is_ok());

    // Another target or kind has its own scope.
    let other = ask(
        &w.steward,
        chain,
        Ask::SetRole {
            member: w.owner2.0.to_hex(),
            role: Role::Editor,
        },
    );
    assert!(verdict(chain, &other).is_ok());

    // An invitation has nothing to replace.
    let d = DeviceKeys::generate().unwrap().public();
    let invite = Ask::Invite {
        name: "Cy".into(),
        role: Role::Viewer,
        device: b64::encode(&d.to_bytes()),
        device_kind: "desktop".into(),
        mailbox: mailbox(&d),
    };
    let replacing = sign(
        &w.steward,
        &chain.space(),
        invite,
        Some(nonce),
        NOW,
        NOW + DAY,
    );
    assert_eq!(
        verdict(chain, &replacing.unwrap()),
        Err(Refused::Superseded)
    );
}

#[test]
fn members_ask_for_their_own_devices_and_leaving_and_owners_for_the_rest() {
    let w = world();
    let chain = w.sc.chain();
    let viewer = &w.viewer.1;
    let d = DeviceKeys::generate().unwrap().public();
    let invite = Ask::Invite {
        name: "Cy".into(),
        role: Role::Editor,
        device: b64::encode(&d.to_bytes()),
        device_kind: "desktop".into(),
        mailbox: mailbox(&d),
    };
    let remove_owner2_dev = Ask::RemoveDevice {
        device: w.owner2.1.id().to_hex(),
    };
    let remove_owner2 = Ask::RemoveMember {
        member: w.owner2.0.to_hex(),
    };
    let demote_owner2 = Ask::SetRole {
        member: w.owner2.0.to_hex(),
        role: Role::Editor,
    };

    // Any member: its own devices and leaving.
    for a in [
        new_device_ask(),
        Ask::RemoveDevice {
            device: viewer.id().to_hex(),
        },
        Ask::RemoveMember {
            member: w.viewer.0.to_hex(),
        },
    ] {
        assert!(
            verdict(chain, &ask(viewer, chain, a.clone())).is_ok(),
            "{a:?}"
        );
    }
    // Not anyone else's, and nothing owners do.
    for a in [
        invite.clone(),
        remove_owner2_dev.clone(),
        remove_owner2.clone(),
        demote_owner2.clone(),
        Ask::Rotate {},
    ] {
        assert_eq!(
            verdict(chain, &ask(viewer, chain, a.clone())),
            Err(Refused::NotAllowed),
            "{a:?}"
        );
    }
    // An owner may.
    for a in [
        invite,
        remove_owner2_dev,
        remove_owner2,
        demote_owner2,
        Ask::Rotate {},
    ] {
        assert!(
            verdict(chain, &ask(&w.steward, chain, a.clone())).is_ok(),
            "{a:?}"
        );
    }
}

#[test]
fn what_the_chain_would_refuse_is_refused_before_anything_is_written() {
    let w = world();
    let chain = w.sc.chain();
    let steward_member = chain.device(w.steward.id()).unwrap().member;
    let by = &w.owner2.1;
    for a in [
        Ask::RemoveMember {
            member: steward_member.to_hex(),
        },
        Ask::SetRole {
            member: steward_member.to_hex(),
            role: Role::Editor,
        },
        Ask::RemoveDevice {
            device: w.steward.id().to_hex(),
        },
        Ask::SetRole {
            member: w.viewer.0.to_hex(),
            role: Role::Viewer,
        },
        Ask::RemoveMember {
            member: MemberId::random().unwrap().to_hex(),
        },
        Ask::RemoveDevice {
            device: w.viewer.1.id().to_hex().to_uppercase(),
        },
        Ask::AddDevice {
            keys: b64::encode(&w.viewer.1.public().to_bytes()),
            device_kind: "desktop".into(),
            mailbox: mailbox(&w.viewer.1.public()),
        },
        Ask::Invite {
            name: " Cy".into(),
            role: Role::Viewer,
            device: b64::encode(&DeviceKeys::generate().unwrap().public().to_bytes()),
            device_kind: "desktop".into(),
            mailbox: mailbox(&w.viewer.1.public()),
        },
    ] {
        assert!(
            matches!(
                verdict(chain, &ask(by, chain, a.clone())),
                Err(Refused::Invalid(_))
            ),
            "{a:?}"
        );
    }
    // The last owner can't leave: the steward's member is always an owner and never leaves.
    assert!(matches!(
        verdict(
            chain,
            &ask(
                &w.steward,
                chain,
                Ask::RemoveMember {
                    member: steward_member.to_hex()
                }
            )
        ),
        Err(Refused::Invalid(_))
    ));
}

#[test]
fn a_removed_device_can_no_longer_ask() {
    let mut w = world();
    let r = ask(&w.viewer.1, w.sc.chain(), Ask::Rotate {});
    w.sc.remove_device(&w.steward, w.viewer.1.id(), w.steward.id(), 0, None)
        .unwrap();
    assert_eq!(verdict(w.sc.chain(), &r), Err(Refused::NotAMember));
}

#[test]
fn an_entry_answers_a_request_once() {
    let mut w = world();
    let r = ask(&w.steward, w.sc.chain(), Ask::Rotate {});
    let checked = verdict(w.sc.chain(), &r).unwrap();
    w.sc.rotate(&w.steward, Some(checked.answer.clone()))
        .unwrap();
    assert!(w.sc.chain().answered(&r.hash()));
    assert!(w.sc.rotate(&w.steward, Some(checked.answer)).is_err());
}

fn verdict_with(
    chain: &Chain,
    r: &SignedRequest,
    seen: Seen,
) -> std::result::Result<Checked, Refused> {
    check(chain, r, NOW, |_, _| Ok(seen))
        .unwrap()
        .map_err(|e| e.why)
}

#[test]
fn the_nonce_table_keeps_a_pair_until_the_request_expires() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(MIGRATION).unwrap();
    let w = world();
    let space = w.sc.chain().space();
    let r = ask(&w.steward, w.sc.chain(), Ask::Rotate {});
    let req = read(&r.bytes).unwrap();
    let seen = |req: &Request| nonce_seen(&conn, &space, req.signer, &req.nonce).unwrap();
    assert_eq!(seen(&req), Seen::New);
    record_nonce(&conn, &space, &req, None, NOW).unwrap();
    assert_eq!(seen(&req), Seen::Applied);
    assert!(record_nonce(&conn, &space, &req, None, NOW).is_err());
    assert_eq!(
        nonce_seen(&conn, &GroupId::random().unwrap(), req.signer, &req.nonce).unwrap(),
        Seen::New
    );
    assert_eq!(prune_nonces(&conn, req.expires_at).unwrap(), 0);
    assert_eq!(prune_nonces(&conn, req.expires_at + 1).unwrap(), 1);
    assert_eq!(seen(&req), Seen::New);
    // Wired through `check`.
    record_nonce(&conn, &space, &req, None, NOW).unwrap();
    let got = check(w.sc.chain(), &r, NOW, |s, n| {
        nonce_seen(&conn, &space, s, n)
    })
    .unwrap();
    assert_eq!(got.map_err(|e| e.why), Err(Refused::Replayed));

    // Kept no longer than the longest lifetime from now, whatever the request says.
    let mut far = req.clone();
    far.nonce = [7; 16];
    far.expires_at = NOW + 100 * DAY;
    record_nonce(&conn, &space, &far, None, NOW).unwrap();
    assert_eq!(prune_nonces(&conn, NOW + 2 * DAY).unwrap(), 1);
    assert_eq!(
        prune_nonces(&conn, NOW + MAX_LIFETIME_MS + CLOCK_SKEW_MS + 1).unwrap(),
        1
    );
}

#[test]
fn a_request_refused_for_good_is_refused_again_for_the_same_reason() {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(MIGRATION).unwrap();
    let w = world();
    let chain = w.sc.chain();
    let space = chain.space();
    let r = ask(&w.viewer.1, chain, Ask::Rotate {});
    let rejected = check(chain, &r, NOW, never_seen).unwrap().unwrap_err();
    assert_eq!(rejected.why, Refused::NotAllowed);
    let req = rejected
        .record
        .expect("kept: the signer checked and it's final");
    record_nonce(&conn, &space, &req, Some(&rejected.why), NOW).unwrap();
    let again = check(chain, &r, NOW, |s, n| nonce_seen(&conn, &space, s, n)).unwrap();
    assert_eq!(
        again.map_err(|e| e.why),
        Err(Refused::Again("not_allowed".into()))
    );

    // What can pass, or wasn't checked to come from the signer, isn't kept.
    let early = sign(
        &w.viewer.1,
        &space,
        Ask::Rotate {},
        None,
        NOW + DAY,
        NOW + 2 * DAY,
    )
    .unwrap();
    let rejected = check(chain, &early, NOW, never_seen).unwrap().unwrap_err();
    assert_eq!(rejected.why, Refused::FromTheFuture);
    assert_eq!(rejected.record, None);
    let mut forged = ask(&w.viewer.1, chain, Ask::Rotate {});
    forged.signature = w.owner2.1.sign(&forged.bytes);
    let rejected = check(chain, &forged, NOW, never_seen).unwrap().unwrap_err();
    assert_eq!(rejected.why, Refused::BadSignature);
    assert_eq!(rejected.record, None);
}

#[test]
fn requests_wait_while_a_removal_waits_for_its_new_request_mailbox() {
    let mut w = world();
    let first = DeviceKeys::generate().unwrap().public();
    w.sc.set_request_mailbox(&w.steward, mailbox(&first))
        .unwrap();
    w.sc.remove_device(&w.steward, w.viewer.1.id(), w.steward.id(), 0, None)
        .unwrap();
    let chain = w.sc.chain();
    assert!(chain.rekey_pending());
    let r = ask(&w.steward, chain, Ask::Rotate {});
    let rejected = check(chain, &r, NOW, never_seen).unwrap().unwrap_err();
    assert_eq!(rejected.why, Refused::RekeyPending);
    assert_eq!(rejected.record, None);
    // The chain takes nothing else until then.
    assert!(w.sc.rotate(&w.steward, None).is_err());
    let second = DeviceKeys::generate().unwrap().public();
    w.sc.set_request_mailbox(&w.steward, mailbox(&second))
        .unwrap();
    assert!(!w.sc.chain().rekey_pending());
    assert!(verdict(w.sc.chain(), &r).is_ok());
}

#[test]
fn an_invitation_is_answered_with_both_entries_or_neither() {
    let mut w = world();
    let before = w.sc.chain().entries().len();
    let d = DeviceKeys::generate().unwrap().public();
    let r = ask(
        &w.steward,
        w.sc.chain(),
        Ask::Invite {
            name: "Cy".into(),
            role: Role::Viewer,
            device: b64::encode(&d.to_bytes()),
            device_kind: "desktop".into(),
            mailbox: mailbox(&d),
        },
    );
    let checked = verdict(w.sc.chain(), &r).unwrap();
    // The device fails (already in the space): the AddMember is taken back too.
    let viewer = w.viewer.1.public();
    assert!(
        w.sc.invite(
            &w.steward,
            "Cy",
            Role::Viewer,
            &viewer,
            DeviceKind::Desktop,
            mailbox(&viewer),
            Some(checked.answer.clone())
        )
        .is_err()
    );
    assert_eq!(w.sc.chain().entries().len(), before);
    assert!(!w.sc.chain().answered(&r.hash()));
    let (member, _) =
        w.sc.invite(
            &w.steward,
            "Cy",
            Role::Viewer,
            &d,
            DeviceKind::Desktop,
            mailbox(&d),
            Some(checked.answer),
        )
        .unwrap();
    assert!(w.sc.chain().answered(&r.hash()));
    assert_eq!(w.sc.chain().device(d.id()).unwrap().member, member);
}

#[test]
fn a_refusal_must_be_small_canonical_and_name_a_plain_reason() {
    let w = world();
    let chain = w.sc.chain();
    let space = b64::encode(&chain.space().0);
    let hash = b64::encode(&[1u8; 32]);
    let signed = |body: String| {
        let mut bytes = b"dn-space-refusal v1\n".to_vec();
        bytes.extend(body.into_bytes());
        let sig = w.steward.sign(&bytes);
        read_refusal(chain, &bytes, &sig)
    };
    let good = format!("{{\"reason\":\"invalid\",\"request\":\"{hash}\",\"space\":\"{space}\"}}");
    assert!(signed(good.clone()).is_ok());
    for bad in [
        good.replace("{", "{ "),
        format!("{{\"space\":\"{space}\",\"reason\":\"invalid\",\"request\":\"{hash}\"}}"),
        good.replace("invalid", "Invalid"),
        good.replace("invalid", &"x".repeat(MAX_REASON + 1)),
        good.replace("invalid", &"x".repeat(MAX_REFUSAL)),
    ] {
        assert!(signed(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn a_refusal_is_believed_only_from_the_steward_of_this_space() {
    let w = world();
    let chain = w.sc.chain();
    let r = ask(&w.viewer.1, chain, Ask::Rotate {});
    let why = verdict(chain, &r).unwrap_err();
    let refusal = refuse(&w.steward, &chain.space(), &r.hash(), &why).unwrap();
    let read = read_refusal(chain, &refusal.bytes, &refusal.signature).unwrap();
    assert_eq!(read.reason(), "not_allowed");
    assert_eq!(read.request(), r.hash());

    let by_owner = refuse(&w.owner2.1, &chain.space(), &r.hash(), &why).unwrap();
    assert!(read_refusal(chain, &by_owner.bytes, &by_owner.signature).is_err());
    let elsewhere = refuse(&w.steward, &GroupId::random().unwrap(), &r.hash(), &why).unwrap();
    assert!(read_refusal(chain, &elsewhere.bytes, &elsewhere.signature).is_err());
}

#[test]
fn every_current_device_holds_a_request_grant_and_the_mailbox_is_in_the_chain() {
    let mut w = world();
    let mut want: Vec<_> = [&w.steward, &w.owner2.1, &w.viewer.1]
        .iter()
        .map(|d| d.public().to_bytes())
        .collect();
    want.sort();
    let mut got: Vec<_> = grantees(w.sc.chain())
        .iter()
        .map(PublicIdentity::to_bytes)
        .collect();
    got.sort();
    assert_eq!(got, want);

    assert!(w.sc.chain().request_mailbox().is_none());
    let requests = DeviceKeys::generate().unwrap().public();
    w.sc.set_request_mailbox(&w.steward, mailbox(&requests))
        .unwrap();
    assert_eq!(w.sc.chain().request_mailbox(), Some(&mailbox(&requests)));

    w.sc.remove_device(&w.steward, w.viewer.1.id(), w.steward.id(), 0, None)
        .unwrap();
    assert_eq!(grantees(w.sc.chain()).len(), 2);
}

#[test]
fn times_that_would_overflow_are_malformed_not_a_panic() {
    let w = world();
    let chain = w.sc.chain();
    // Canonical JSON holds integers up to 2^53, so the extremes can't be signed or read.
    assert!(
        sign(
            &w.viewer.1,
            &chain.space(),
            Ask::Rotate {},
            None,
            -1,
            i64::MAX
        )
        .is_err()
    );
    let good = ask(&w.viewer.1, chain, Ask::Rotate {});
    let text = String::from_utf8(good.bytes).unwrap();
    let huge = text.replace(&format!("{}", NOW + DAY), &i64::MAX.to_string());
    assert!(read(huge.as_bytes()).is_err());
    // The largest that can be: still refused, and no overflow.
    let max = (1i64 << 53) - 1;
    for (signed_at, expires_at) in [(-max, max), (max, -max)] {
        let r = sign(
            &w.viewer.1,
            &chain.space(),
            Ask::Rotate {},
            None,
            signed_at,
            expires_at,
        )
        .unwrap();
        assert!(
            matches!(verdict(chain, &r), Err(Refused::Malformed(_))),
            "{signed_at} {expires_at}"
        );
    }
}

#[test]
fn a_new_device_reusing_a_known_signing_key_is_refused_before_anything_is_written() {
    let mut w = world();
    let viewer_key = w.viewer.1.public();
    // The viewer's signing key with a fresh agreement key: another id, the same signer.
    let fresh = DeviceKeys::generate().unwrap().public();
    let mut bytes = viewer_key.to_bytes();
    bytes[32..].copy_from_slice(&fresh.to_bytes()[32..]);
    let crafted = PublicIdentity::from_bytes(&bytes);
    assert_ne!(crafted.id(), viewer_key.id());
    let add = Ask::AddDevice {
        keys: b64::encode(&crafted.to_bytes()),
        device_kind: "desktop".into(),
        mailbox: mailbox(&fresh),
    };
    let invite = Ask::Invite {
        name: "Cy".into(),
        role: Role::Viewer,
        device: b64::encode(&crafted.to_bytes()),
        device_kind: "desktop".into(),
        mailbox: mailbox(&fresh),
    };
    // Removed devices count too.
    w.sc.remove_device(&w.steward, w.viewer.1.id(), w.steward.id(), 0, None)
        .unwrap();
    let chain = w.sc.chain();
    for a in [add, invite] {
        assert!(
            matches!(
                verdict(chain, &ask(&w.steward, chain, a.clone())),
                Err(Refused::Invalid(_))
            ),
            "{a:?}"
        );
    }
}

#[test]
fn a_nonce_answers_once_whoever_signs_it() {
    let mut w = world();
    let first = ask(&w.steward, w.sc.chain(), Ask::Rotate {});
    let checked = verdict(w.sc.chain(), &first).unwrap();
    let nonce = checked.request.nonce;
    w.sc.rotate(&w.steward, Some(checked.answer)).unwrap();
    assert!(w.sc.chain().nonce_applied(&nonce));

    // Another owner's request that takes over that nonce is a replay.
    let other = &w.owner2.1;
    let text = String::from_utf8(ask(other, w.sc.chain(), Ask::Rotate {}).bytes).unwrap();
    let old = read(text.as_bytes()).unwrap().nonce;
    let bytes = text.replace(&hex(&old), &hex(&nonce)).into_bytes();
    let reused = SignedRequest {
        signature: other.sign(&bytes),
        bytes,
    };
    assert_eq!(verdict(w.sc.chain(), &reused), Err(Refused::Replayed));

    // And the chain itself refuses a second entry applying it.
    let answer = Answer {
        request: b64::encode(&reused.hash()),
        nonce: b64::encode(&nonce),
    };
    assert!(w.sc.rotate(&w.steward, Some(answer)).is_err());
}

#[test]
fn what_the_chain_records_of_answers_survives_a_reload() {
    let mut w = world();
    let r = ask(
        &w.steward,
        w.sc.chain(),
        Ask::SetRole {
            member: w.viewer.0.to_hex(),
            role: Role::Editor,
        },
    );
    let checked = verdict(w.sc.chain(), &r).unwrap();
    w.sc.set_role(
        &w.steward,
        w.viewer.0,
        Role::Editor,
        &[(w.viewer.1.id(), 0)],
        Some(checked.answer),
    )
    .unwrap();
    let reloaded = Chain::from_entries(w.sc.chain().entries(), &w.steward.public()).unwrap();
    assert!(reloaded.answered(&r.hash()));
    assert!(reloaded.nonce_applied(&checked.request.nonce));
    assert_eq!(
        reloaded.applied_nonce("set_role", &w.viewer.0.to_hex()),
        Some(checked.request.nonce)
    );
}

#[test]
fn after_a_removal_the_request_mailbox_is_a_new_one() {
    let mut w = world();
    let first = DeviceKeys::generate().unwrap().public();
    w.sc.set_request_mailbox(&w.steward, mailbox(&first))
        .unwrap();
    w.sc.remove_device(&w.steward, w.viewer.1.id(), w.steward.id(), 0, None)
        .unwrap();
    assert!(
        w.sc.set_request_mailbox(&w.steward, mailbox(&first))
            .is_err()
    );
    let second = DeviceKeys::generate().unwrap().public();
    w.sc.set_request_mailbox(&w.steward, mailbox(&second))
        .unwrap();
    assert_eq!(w.sc.chain().request_mailbox(), Some(&mailbox(&second)));
    assert!(
        grantees(w.sc.chain())
            .iter()
            .all(|g| g.id() != w.viewer.1.id())
    );
}

#[test]
fn only_the_stewards_member_names_the_backup_owner() {
    let mut w = world();
    let ana = w.sc.chain().device(w.steward.id()).unwrap().member;
    let laptop = DeviceKeys::generate().unwrap();
    w.sc.add_device(
        &w.steward,
        &laptop.public(),
        DeviceKind::Desktop,
        ana,
        mailbox(&laptop.public()),
        None,
    )
    .unwrap();
    let chain = w.sc.chain();
    let steward = chain.steward_at(chain.term()).unwrap();
    let statement = crate::space::chain::standby_statement(
        &w.owner2.1,
        &chain.space(),
        &steward,
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let name = Ask::SetStandby {
        standby: Some(w.owner2.1.id().to_hex()),
        statement: Some(statement),
    };
    // From the steward's person's other device: allowed, and it reads back as signed.
    let r = ask(&laptop, chain, name.clone());
    assert_eq!(read(&r.bytes).unwrap().ask, name);
    assert!(verdict(chain, &r).is_ok());
    // Another owner may not, even to name itself.
    assert_eq!(
        verdict(chain, &ask(&w.owner2.1, chain, name)),
        Err(Refused::NotAllowed)
    );
    // Half a designation is refused.
    let half = Ask::SetStandby {
        standby: Some(w.owner2.1.id().to_hex()),
        statement: None,
    };
    assert!(matches!(
        verdict(chain, &ask(&laptop, chain, half)),
        Err(Refused::Invalid(_))
    ));
    let clear = Ask::SetStandby {
        standby: None,
        statement: None,
    };
    assert!(verdict(chain, &ask(&laptop, chain, clear)).is_ok());
}

#[test]
fn a_backup_owner_request_is_checked_as_the_chain_would() {
    let mut w = world();
    let ana = w.sc.chain().device(w.steward.id()).unwrap().member;
    let (phone, own) = (
        DeviceKeys::generate().unwrap(),
        DeviceKeys::generate().unwrap(),
    );
    w.sc.add_device(
        &w.steward,
        &phone.public(),
        DeviceKind::Phone,
        w.owner2.0,
        mailbox(&phone.public()),
        None,
    )
    .unwrap();
    w.sc.add_device(
        &w.steward,
        &own.public(),
        DeviceKind::Desktop,
        ana,
        mailbox(&own.public()),
        None,
    )
    .unwrap();
    let chain = w.sc.chain();
    let steward = chain.steward_at(chain.term()).unwrap();
    for d in [&phone, &own, &w.viewer.1] {
        let st =
            crate::space::chain::standby_statement(d, &chain.space(), &steward, 0, NOW, NOW + DAY)
                .unwrap();
        let name = Ask::SetStandby {
            standby: Some(d.id().to_hex()),
            statement: Some(st),
        };
        assert!(matches!(
            verdict(chain, &ask(&own, chain, name)),
            Err(Refused::Invalid(_))
        ));
    }
    // A statement signed by another device than the one named.
    let st = crate::space::chain::standby_statement(
        &w.viewer.1,
        &chain.space(),
        &steward,
        0,
        NOW,
        NOW + DAY,
    )
    .unwrap();
    let name = Ask::SetStandby {
        standby: Some(w.owner2.1.id().to_hex()),
        statement: Some(st),
    };
    assert!(matches!(
        verdict(chain, &ask(&own, chain, name)),
        Err(Refused::Invalid(_))
    ));
}
