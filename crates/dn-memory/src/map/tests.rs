use super::*;
use crate::{Kind, Settings, add_user, forget, get, remove_by_origin, set_settings};
use dn_core::origin::{OriginId, Stamp};

fn db() -> Connection {
    let c = dn_store::open_in_memory(&[]).unwrap();
    for m in crate::migrations() {
        c.execute_batch(m).unwrap();
    }
    c
}

fn msg(id: &str) -> Source {
    Source {
        kind: SourceKind::Message,
        ref_id: id.into(),
        conversation_id: None,
        title: "Registration paperwork".into(),
        at: 1,
        quote: None,
    }
}

fn party(address: &str, name: Option<&str>, domain: Option<&str>) -> Party {
    Party {
        address: address.into(),
        display_name: name.map(Into::into),
        registrable_domain: domain.map(Into::into),
    }
}

fn received(id: &str, from: Party, authenticated: bool) -> Observation {
    Observation {
        scope: Scope::Account,
        source: msg(id),
        authenticated,
        sent_by_user: false,
        from,
        to: Vec::new(),
        origins: Origins::new(),
    }
}

fn dana() -> Party {
    party("D.Ruiz@Example.org", Some("Dana Ruiz"), Some("example.org"))
}

fn one(c: &Connection, kind: AliasKind, value: &str) -> Entity {
    match lookup(c, &[Scope::Account], kind, value).unwrap() {
        Lookup::One(e) => e,
        other => panic!("{value}: {other:?}"),
    }
}

fn count(c: &Connection, table: &str) -> i64 {
    c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn an_authenticated_senders_headers_are_active_at_once() {
    let c = db();
    let o = observe(&c, &received("m1", dana(), true)).unwrap();
    assert!(o.refused.is_empty(), "{:?}", o.refused);
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    assert_eq!((p.kind, p.name.as_str()), (EntityKind::Person, "Dana Ruiz"));
    assert_eq!(o.entities, vec![p.id.clone()]);
    let org = one(&c, AliasKind::Domain, "example.org");
    assert_eq!(org.kind, EntityKind::Organisation);
    let links = active_links(&c, &p.id).unwrap();
    assert_eq!(links.len(), 1);
    let l = &links[0];
    assert_eq!(
        (
            l.kind,
            l.other_id.as_deref(),
            l.status,
            l.trust,
            l.third_party
        ),
        (
            LinkKind::WorksAt,
            Some(org.id.as_str()),
            Status::Active,
            Trust::OwnContent,
            false
        )
    );
    assert_eq!(l.created_by, HEADERS);
    assert_eq!(l.sources, vec![msg("m1")]);
    // The same mail again adds nothing; another one adds its source.
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(&c, &received("m2", dana(), true)).unwrap();
    assert_eq!(count(&c, "memory_entities"), 2);
    assert_eq!(active_links(&c, &p.id).unwrap()[0].sources.len(), 2);
}

#[test]
fn an_unauthenticated_sender_gives_only_an_address() {
    let c = db();
    let mut m = received("m1", dana(), false);
    m.to = vec![party("ana@example.net", None, None)];
    let o = observe(&c, &m).unwrap();
    let whats: Vec<_> = o.refused.iter().map(|r| (r.what, r.why)).collect();
    assert_eq!(
        whats,
        [
            (Refusable::NameAlias, RefusedWhy::NotVouched),
            (Refusable::DomainAlias, RefusedWhy::NotVouched),
            (Refusable::WorksAt, RefusedWhy::NotVouched),
        ]
    );
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    // Named by its address, not by what the mail claims.
    assert_eq!(p.name, "d.ruiz@example.org");
    assert_eq!(count(&c, "memory_links"), 0);
    assert_eq!(
        count(&c, "memory_entities"),
        1,
        "recipients of unauthenticated mail are skipped"
    );
    // A forged From can't add a name to someone known.
    observe(&c, &received("m2", dana(), true)).unwrap();
    let known = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let forged = party("d.ruiz@example.org", Some("Your bank"), Some("example.org"));
    observe(&c, &received("m3", forged, false)).unwrap();
    let names: Vec<_> = entity(&c, &known.id)
        .unwrap()
        .unwrap()
        .aliases
        .into_iter()
        .filter(|a| a.kind == AliasKind::Name)
        .map(|a| a.value)
        .collect();
    // The authenticated mail's name only.
    assert_eq!(names, ["Dana Ruiz"]);
}

#[test]
fn received_mails_recipients_get_an_address_only() {
    let c = db();
    let mut m = received("m1", dana(), true);
    m.to = vec![party(
        "jonas@example.com",
        Some("Jonas Weber"),
        Some("example.com"),
    )];
    let o = observe(&c, &m).unwrap();
    assert_eq!(o.entities.len(), 2);
    let j = one(&c, AliasKind::Email, "jonas@example.com");
    assert_eq!(j.name, "jonas@example.com");
    assert!(active_links(&c, &j.id).unwrap().is_empty());
    assert!(matches!(
        lookup(&c, &[Scope::Account], AliasKind::Domain, "example.com").unwrap(),
        Lookup::None
    ));
}

#[test]
fn a_shared_mail_domain_never_names_an_organisation() {
    let c = db();
    let o = observe(
        &c,
        &received(
            "m1",
            party("dana@gmail.com", Some("Dana"), Some("gmail.com")),
            true,
        ),
    )
    .unwrap();
    assert!(
        o.refused
            .iter()
            .all(|r| r.why == RefusedWhy::SharedMailDomain)
    );
    assert_eq!(o.refused.len(), 2);
    assert_eq!(count(&c, "memory_entities"), 1);
    let org = add_entity(&c, Scope::Account, EntityKind::Organisation, "Example Ltd").unwrap();
    assert!(matches!(
        add_alias(&c, &org.id, AliasKind::Domain, "gmail.com"),
        Err(MemoryError::Invalid(_))
    ));
}

#[test]
fn a_registrable_domain_must_contain_the_address() {
    let c = db();
    let o = observe(
        &c,
        &received(
            "m1",
            party("d.ruiz@example.org", None, Some("evil.test")),
            true,
        ),
    )
    .unwrap();
    assert_eq!(o.refused[0].why, RefusedWhy::DomainMismatch);
    assert_eq!(count(&c, "memory_links"), 0);
    // A subdomain's address fits its registrable domain.
    let o = observe(
        &c,
        &received(
            "m2",
            party("x@mail.example.com", None, Some("example.com")),
            true,
        ),
    )
    .unwrap();
    assert!(o.refused.is_empty());
    assert!(matches!(
        observe(
            &c,
            &received("m3", party("not an address", None, None), true)
        )
        .unwrap()
        .refused[0]
            .why,
        RefusedWhy::BadAddress
    ));
}

#[test]
fn received_mail_never_adds_to_the_persons_own_entity() {
    let c = db();
    let me = set_self(&c, Scope::Account, "You", &["me@example.net"]).unwrap();
    let before = entity(&c, &me.id).unwrap().unwrap().aliases.len();
    let o = observe(
        &c,
        &received(
            "m1",
            party("me@example.net", Some("Someone else"), Some("example.net")),
            true,
        ),
    )
    .unwrap();
    assert!(o.entities.is_empty());
    assert_eq!(entity(&c, &me.id).unwrap().unwrap().aliases.len(), before);
    assert_eq!(count(&c, "memory_links"), 0);
    // The person's own sent mail vouches for its recipients' addresses only: a reply's
    // display names are copied from the mail it answers.
    let sent = Observation {
        sent_by_user: true,
        from: party("me@example.net", None, None),
        to: vec![dana()],
        ..received("m2", party("", None, None), false)
    };
    let o = observe(&c, &sent).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    assert_eq!(p.name, "d.ruiz@example.org");
    assert!(active_links(&c, &p.id).unwrap().is_empty());
    assert_eq!(
        o.refused.iter().map(|r| r.what).collect::<Vec<_>>(),
        [
            Refusable::NameAlias,
            Refusable::DomainAlias,
            Refusable::WorksAt
        ]
    );
}

#[test]
fn multi_tenant_and_free_domains_never_name_an_organisation() {
    for d in [
        "evil.onmicrosoft.com",
        "onmicrosoft.com",
        "x.googlegroups.com",
        "duck.com",
        "tuta.com",
        "mail.de",
        "seznam.cz",
        "naver.com",
        "att.net",
        "mail.co.uk",
    ] {
        assert!(is_shared_mail_domain(d), "{d}");
    }
    assert!(!is_shared_mail_domain("example.org"));
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let o = observe(
        &c,
        &received(
            "m2",
            party(
                "ceo@evil.onmicrosoft.com",
                Some("Jonas Weber"),
                Some("evil.onmicrosoft.com"),
            ),
            true,
        ),
    )
    .unwrap();
    assert!(o.refused.iter().any(|r| r.what == Refusable::WorksAt));
    // A new domain makes a new organisation, even when one is named like it.
    let org = one(&c, AliasKind::Domain, "example.org");
    rename_entity(&c, &org.id, "other.org").unwrap();
    observe(
        &c,
        &received(
            "m3",
            party("x@other.org", Some("Ana Silva"), Some("other.org")),
            true,
        ),
    )
    .unwrap();
    let other = one(&c, AliasKind::Domain, "other.org");
    assert_ne!(other.id, org.id);
    assert!(
        entity(&c, &org.id)
            .unwrap()
            .unwrap()
            .aliases
            .iter()
            .all(|a| a.value != "other.org")
    );
}

#[test]
fn undo_doesnt_bring_back_a_forgotten_mails_name() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(
        &c,
        &received("m2", party("d.ruiz@example.org", None, None), true),
    )
    .unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    assert_eq!(p.name, "Dana Ruiz");
    let held = delete_entity(&c, &p.id).unwrap();
    forget(&c, Forget::Source(SourceKind::Message, "m1")).unwrap();
    restore_entity(&c, &held, |_| true, |_| true).unwrap();
    assert_eq!(
        get_entity(&c, &p.id).unwrap().unwrap().name,
        "d.ruiz@example.org"
    );
    // The same through a merge's Undo.
    observe(
        &c,
        &received(
            "m3",
            party("jonas@example.com", Some("Jonas Weber"), None),
            true,
        ),
    )
    .unwrap();
    let j = one(&c, AliasKind::Email, "jonas@example.com");
    let m = merge(&c, &j.id, &p.id).unwrap();
    forget(&c, Forget::Source(SourceKind::Message, "m3")).unwrap();
    unmerge(&c, &m, |_| true, |_| true).ok();
    assert!(
        get_entity(&c, &j.id)
            .unwrap()
            .is_none_or(|e| e.name != "Jonas Weber")
    );
}

#[test]
fn a_memory_and_its_entity_share_a_scope() {
    let c = db();
    let p = add_entity(
        &c,
        Scope::Project("p1".into()),
        EntityKind::Person,
        "Dana Ruiz",
    )
    .unwrap();
    let it = add_user(
        &c,
        Scope::Account,
        Kind::Commitment,
        "Dana Ruiz",
        "Send the draft",
        None,
    )
    .unwrap();
    assert!(matches!(
        set_subject_entity(&c, &it.id, Some(&p.id)),
        Err(MemoryError::Invalid(_))
    ));
    let l = NewLink {
        kind: LinkKind::OwesUser,
        entity_id: p.id.clone(),
        other_id: None,
        target: None,
        item_id: Some(it.id.clone()),
        due_at: None,
        source: None,
    };
    assert!(matches!(link(&c, l.clone()), Err(MemoryError::Invalid(_))));
    let mine = add_user(
        &c,
        Scope::Project("p1".into()),
        Kind::Commitment,
        "Dana Ruiz",
        "Send it",
        None,
    )
    .unwrap();
    set_subject_entity(&c, &mine.id, Some(&p.id)).unwrap();
    link(
        &c,
        NewLink {
            item_id: Some(mine.id),
            ..l
        },
    )
    .unwrap();
}

#[test]
fn the_same_name_is_proposed_as_a_merge_never_merged() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(
        &c,
        &received(
            "m2",
            party("dana@example.net", Some("dana ruiz"), None),
            true,
        ),
    )
    .unwrap();
    assert_eq!(
        list_entities(
            &c,
            &EntityFilter {
                kind: Some(EntityKind::Person),
                ..Default::default()
            }
        )
        .unwrap()
        .len(),
        2
    );
    // The newcomer is listed by its address; the name stays an alias of it.
    let newcomer = one(&c, AliasKind::Email, "dana@example.net");
    assert_eq!(newcomer.name, "dana@example.net");
    assert!(matches!(
        lookup(&c, &[Scope::Account], AliasKind::Name, "Dana Ruiz").unwrap(),
        Lookup::Ambiguous(v) if v.len() == 2
    ));
    let props = merge_proposals(&c).unwrap();
    assert_eq!(props.len(), 1);
    assert_eq!(props[0].reason, "same_name");
    keep_separate(&c, &props[0].id).unwrap();
    assert!(merge_proposals(&c).unwrap().is_empty());
}

#[test]
fn hidden_characters_long_names_and_huge_recipient_lists_are_refused() {
    let c = db();
    let o = observe(
        &c,
        &received(
            "m1",
            party(
                "a@example.org",
                Some("Dana\u{202E}zuR"),
                Some("example.org"),
            ),
            true,
        ),
    )
    .unwrap();
    assert_eq!(o.refused[0].why, RefusedWhy::BadName);
    assert_eq!(
        one(&c, AliasKind::Email, "a@example.org").name,
        "a@example.org"
    );
    let long = "x".repeat(MAX_NAME_CHARS + 1);
    let o = observe(
        &c,
        &received("m2", party("b@example.org", Some(&long), None), true),
    )
    .unwrap();
    assert_eq!(o.refused[0].why, RefusedWhy::BadName);
    assert!(matches!(
        add_entity(&c, Scope::Account, EntityKind::Person, "Dana\u{200B}"),
        Err(MemoryError::Invalid(_))
    ));
    assert!(normalize_address("dana\u{202E}@example.org").is_none());
    let mut m = received("m3", party("c@example.org", None, None), true);
    m.to = (0..MAX_RECIPIENTS + 3)
        .map(|i| party(&format!("r{i}@example.com"), None, None))
        .collect();
    let o = observe(&c, &m).unwrap();
    assert_eq!(
        o.refused
            .iter()
            .filter(|r| r.why == RefusedWhy::TooManyRecipients)
            .count(),
        3
    );
    assert_eq!(o.entities.len(), MAX_RECIPIENTS + 1);
}

#[test]
fn an_alias_naming_two_entities_is_ambiguous_and_nothing_is_added() {
    let c = db();
    let a = add_entity(&c, Scope::Account, EntityKind::Person, "Dana Ruiz").unwrap();
    let b = add_entity(&c, Scope::Account, EntityKind::Person, "Dana R.").unwrap();
    // Two entities with one address can't be made by hand any more (AliasTaken); a copy that
    // came from elsewhere is still handled.
    for e in [&a, &b] {
        c.execute(
            "INSERT INTO memory_aliases (id, entity_id, kind, value, created_by, origins, created_at) \
             VALUES (?1, ?2, 'email', 'd.ruiz@example.org', 'user', NULL, 1)",
            params![dn_core::Id::new().to_string(), e.id],
        )
        .unwrap();
    }
    let o = observe(&c, &received("m1", dana(), true)).unwrap();
    assert_eq!(o.ambiguous.len(), 1);
    assert_eq!(o.ambiguous[0].1.len(), 2);
    assert!(o.entities.is_empty());
    assert_eq!(count(&c, "memory_links"), 0);
    assert!(matches!(
        lookup(&c, &[Scope::Account], AliasKind::Email, "D.Ruiz@example.org").unwrap(),
        Lookup::Ambiguous(v) if v.len() == 2
    ));
}

fn works_at(c: &Connection) -> (Entity, Entity) {
    let p = add_entity(c, Scope::Account, EntityKind::Person, "Dana Ruiz").unwrap();
    let o = add_entity(c, Scope::Account, EntityKind::Organisation, "Example Ltd").unwrap();
    (p, o)
}

fn suggestion(p: &Entity, o: &Entity, third_party: bool) -> LinkSuggestion {
    LinkSuggestion {
        link: NewLink {
            kind: LinkKind::WorksAt,
            entity_id: p.id.clone(),
            other_id: Some(o.id.clone()),
            target: None,
            item_id: None,
            due_at: None,
            source: None,
        },
        third_party,
        created_by: "model:qwen3-8b@memory-extract-v1".into(),
        sources: vec![msg("m1")],
        origins: Origins::new(),
    }
}

#[test]
fn a_proposed_link_always_waits_and_a_claim_stays_a_claim() {
    let c = db();
    set_settings(
        &c,
        &Scope::Account,
        Settings {
            remember_automatically: true,
            ..Settings::default()
        },
    )
    .unwrap();
    let (p, o) = works_at(&c);
    let own = propose_link(&c, suggestion(&p, &o, false)).unwrap();
    assert_eq!(
        (own.status, own.trust),
        (Status::Pending, Trust::OwnContent)
    );
    let claim = propose_link(&c, suggestion(&p, &o, true)).unwrap();
    assert_eq!(
        (claim.status, claim.trust),
        (Status::Pending, Trust::ThirdParty)
    );
    assert!(
        active_links(&c, &p.id).unwrap().is_empty(),
        "pending links are never used"
    );
    assert_eq!(pending_links(&c).unwrap().len(), 2);
    let kept = keep_link(&c, &claim.id).unwrap();
    assert_eq!(
        (kept.status, kept.trust, kept.third_party),
        (Status::Active, Trust::UserConfirmed, true)
    );
    dismiss_link(&c, &own.id).unwrap();
    assert!(pending_links(&c).unwrap().is_empty());
    // The rules on who proposes.
    let mut s = suggestion(&p, &o, false);
    s.created_by = "user".into();
    assert!(matches!(propose_link(&c, s), Err(MemoryError::Invalid(_))));
    let mut s = suggestion(&p, &o, false);
    s.sources.clear();
    assert!(matches!(propose_link(&c, s), Err(MemoryError::Invalid(_))));
    let mut s = suggestion(&p, &o, false);
    s.origins = Origins::one(
        OriginId::mcp("gmail").unwrap(),
        Stamp {
            generation: 0,
            first_at_ms: 1,
        },
    );
    assert!(matches!(propose_link(&c, s), Err(MemoryError::Invalid(_))));
}

#[test]
fn a_link_must_fit_its_entities() {
    let c = db();
    let (p, o) = works_at(&c);
    let proj = add_entity(&c, Scope::Account, EntityKind::Project, "Found the company").unwrap();
    let me = set_self(&c, Scope::Account, "You", &[]).unwrap();
    let l = |kind, entity: &Entity, other: Option<&Entity>, target: Option<&str>| NewLink {
        kind,
        entity_id: entity.id.clone(),
        other_id: other.map(|o| o.id.clone()),
        target: target.map(Into::into),
        item_id: None,
        due_at: None,
        source: None,
    };
    for bad in [
        l(LinkKind::WorksAt, &p, Some(&proj), None),
        l(LinkKind::MemberOf, &p, Some(&o), None),
        l(LinkKind::About, &proj, None, None),
        l(LinkKind::OwesUser, &proj, None, None),
        l(LinkKind::WorksAt, &me, Some(&o), None),
    ] {
        assert!(matches!(link(&c, bad), Err(MemoryError::Invalid(_))));
    }
    for good in [
        l(LinkKind::WorksAt, &p, Some(&o), None),
        l(LinkKind::MemberOf, &o, Some(&proj), None),
        l(LinkKind::About, &proj, None, Some("message:m1")),
        l(LinkKind::OwesUser, &p, None, None),
    ] {
        let made = link(&c, good).unwrap();
        assert_eq!(
            (made.status, made.trust),
            (Status::Active, Trust::UserStated)
        );
    }
}

#[test]
fn what_the_person_removes_isnt_made_again() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let l = active_links(&c, &p.id).unwrap().remove(0);
    remove_link(&c, &l.id).unwrap();
    observe(&c, &received("m2", dana(), true)).unwrap();
    let again = pending_links(&c).unwrap();
    assert_eq!(
        again.len(),
        1,
        "a removed link comes back only as a suggestion"
    );
    assert!(active_links(&c, &p.id).unwrap().is_empty());
    // A removed address isn't made into a person again.
    let alias = entity(&c, &p.id)
        .unwrap()
        .unwrap()
        .aliases
        .into_iter()
        .find(|a| a.kind == AliasKind::Email)
        .unwrap();
    remove_alias(&c, &alias.id).unwrap();
    let o = observe(&c, &received("m3", dana(), true)).unwrap();
    assert_eq!(o.refused[0].why, RefusedWhy::RemovedByYou);
    assert!(matches!(
        lookup(
            &c,
            &[Scope::Account],
            AliasKind::Email,
            "d.ruiz@example.org"
        )
        .unwrap(),
        Lookup::None
    ));
    // Adding it back by hand clears that.
    add_alias(&c, &p.id, AliasKind::Email, "d.ruiz@example.org").unwrap();
    assert!(
        observe(&c, &received("m4", dana(), true))
            .unwrap()
            .refused
            .is_empty()
    );
}

#[test]
fn deleting_an_entity_keeps_its_memories_as_plain_text() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let it = add_user(
        &c,
        Scope::Account,
        Kind::Person,
        "Dana Ruiz",
        "Prefers calls",
        None,
    )
    .unwrap();
    set_subject_entity(&c, &it.id, Some(&p.id)).unwrap();
    assert_eq!(items_about(&c, &p.id).unwrap(), vec![it.id.clone()]);
    let d = delete_entity(&c, &p.id).unwrap();
    assert!(get_entity(&c, &p.id).unwrap().is_none());
    assert!(matches!(
        lookup(
            &c,
            &[Scope::Account],
            AliasKind::Email,
            "d.ruiz@example.org"
        )
        .unwrap(),
        Lookup::None
    ));
    let kept = get(&c, &it.id).unwrap().unwrap();
    assert_eq!(kept.subject, "Dana Ruiz");
    assert!(items_about(&c, &p.id).unwrap().is_empty());
    // Undo brings back the entity, its aliases, its link and the memory's subject.
    restore_entity(&c, &d, |_| true, |_| true).unwrap();
    assert_eq!(entity(&c, &p.id).unwrap().unwrap(), d.detail.clone());
    assert_eq!(items_about(&c, &p.id).unwrap(), vec![it.id]);
}

#[test]
fn forgetting_a_source_removes_only_what_came_from_it() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(&c, &received("m2", dana(), true)).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    add_alias(&c, &p.id, AliasKind::Name, "Dana").unwrap();
    forget(&c, Forget::Source(SourceKind::Message, "m1")).unwrap();
    assert_eq!(
        active_links(&c, &p.id).unwrap().len(),
        1,
        "m2 still says so"
    );
    forget(&c, Forget::Source(SourceKind::Message, "m2")).unwrap();
    // The person's own alias keeps the entity; the organisation the mail made is gone.
    let d = entity(&c, &p.id).unwrap().unwrap();
    assert_eq!(
        d.aliases
            .iter()
            .map(|a| a.value.as_str())
            .collect::<Vec<_>>(),
        ["Dana"]
    );
    assert!(d.links.is_empty());
    assert!(matches!(
        lookup(&c, &[Scope::Account], AliasKind::Domain, "example.org").unwrap(),
        Lookup::None
    ));
    // An Undo can't bring back what came only from a forgotten mail.
    observe(
        &c,
        &received("m3", party("jonas@example.com", None, None), true),
    )
    .unwrap();
    let j = one(&c, AliasKind::Email, "jonas@example.com");
    let held = delete_entity(&c, &j.id).unwrap();
    forget(&c, Forget::Source(SourceKind::Message, "m3")).unwrap();
    assert!(matches!(
        restore_entity(&c, &held, |_| true, |_| true),
        Err(MemoryError::SourcesGone)
    ));
    assert!(get_entity(&c, &j.id).unwrap().is_none());
    // Seeing the forgotten mail again doesn't bring it back either.
    assert!(matches!(
        observe(
            &c,
            &received("m3", party("jonas@example.com", None, None), true)
        ),
        Err(MemoryError::SourcesGone)
    ));
}

#[test]
fn a_forgotten_mails_name_doesnt_stay_on_the_entity() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(
        &c,
        &received("m2", party("d.ruiz@example.org", None, None), true),
    )
    .unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    assert_eq!(p.name, "Dana Ruiz");
    forget(&c, Forget::Source(SourceKind::Message, "m1")).unwrap();
    assert_eq!(
        get_entity(&c, &p.id).unwrap().unwrap().name,
        "d.ruiz@example.org"
    );
    // A name the person gave is theirs, whatever is forgotten.
    rename_entity(&c, &p.id, "Dana").unwrap();
    forget(&c, Forget::Source(SourceKind::Message, "m2")).unwrap();
    assert_eq!(get_entity(&c, &p.id).unwrap().unwrap().name, "Dana");
}

#[test]
fn disguises_in_names_and_domains_are_refused() {
    let c = db();
    // Mixed scripts (a Cyrillic а) and a display name that is another address.
    for (i, n) in [
        "D\u{0430}na Ruiz",
        "ceo@example.org",
        "Dana\u{00AD}Ruiz",
        "Dana\u{E0041}",
    ]
    .into_iter()
    .enumerate()
    {
        let o = observe(
            &c,
            &received(
                &format!("m{i}"),
                party(&format!("x{i}@example.net"), Some(n), None),
                true,
            ),
        )
        .unwrap();
        assert_eq!(o.refused[0].why, RefusedWhy::BadName, "{n:?}");
    }
    // A lookalike spelled all in one script still reads as the known name.
    observe(&c, &received("m10", dana(), true)).unwrap();
    observe(
        &c,
        &received("m11", party("y@example.net", Some("Dаnа Ruіz"), None), true),
    )
    .ok();
    observe(
        &c,
        &received(
            "m12",
            party("z@example.net", Some("DANA  ruiz"), None),
            true,
        ),
    )
    .unwrap();
    assert_eq!(merge_proposals(&c).unwrap().len(), 1);
    // Country domains of shared providers, and domains that aren't A-labels.
    assert!(is_shared_mail_domain("yahoo.co.uk") && is_shared_mail_domain("outlook.de"));
    let o = observe(
        &c,
        &received(
            "m13",
            party("a@yahoo.co.uk", Some("Ana"), Some("yahoo.co.uk")),
            true,
        ),
    )
    .unwrap();
    assert!(
        o.refused
            .iter()
            .any(|r| r.why == RefusedWhy::SharedMailDomain)
    );
    assert!(normalize_domain("exаmple.org").is_none());
    assert_eq!(
        normalize_domain("xn--exmple-cua.org").as_deref(),
        Some("xn--exmple-cua.org")
    );
}

#[test]
fn many_senders_with_one_name_make_one_proposal_each() {
    let c = db();
    for i in 0..5 {
        observe(
            &c,
            &received(
                &format!("m{i}"),
                party(&format!("p{i}@example.net"), Some("Dana Ruiz"), None),
                true,
            ),
        )
        .unwrap();
    }
    assert_eq!(merge_proposals(&c).unwrap().len(), 4);
}

#[test]
fn a_second_origins_touch_is_removed_with_it() {
    let c = db();
    let (gmail, outlook) = (
        OriginId::mcp("gmail").unwrap(),
        OriginId::mcp("outlook").unwrap(),
    );
    let mut m = received("m1", dana(), true);
    m.origins = Origins::one(
        gmail.clone(),
        dn_store::retention::stamp(&c, &gmail).unwrap(),
    );
    observe(&c, &m).unwrap();
    let stamp = dn_store::retention::stamp(&c, &outlook).unwrap();
    let mut m = received("m2", dana(), true);
    m.origins = Origins::one(outlook.clone(), stamp);
    observe(&c, &m).unwrap();
    remove_by_origin(
        &c,
        &Removal::Revoke {
            origin: outlook,
            up_to_generation: stamp.generation,
        },
    )
    .unwrap();
    let left: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM memory_map_sources WHERE ref_id = 'm2'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn merge_moves_everything_and_undo_takes_it_back() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let a = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let b = add_entity(&c, Scope::Account, EntityKind::Person, "Dana").unwrap();
    add_alias(&c, &b.id, AliasKind::Email, "dana@example.net").unwrap();
    let it = add_user(&c, Scope::Account, Kind::Person, "Dana", "Likes tea", None).unwrap();
    set_subject_entity(&c, &it.id, Some(&b.id)).unwrap();
    let before_a = entity(&c, &a.id).unwrap().unwrap();
    let before_b = entity(&c, &b.id).unwrap().unwrap();
    let m = merge(&c, &b.id, &a.id).unwrap();
    assert!(get_entity(&c, &b.id).unwrap().is_none());
    assert_eq!(one(&c, AliasKind::Email, "dana@example.net").id, a.id);
    assert_eq!(items_about(&c, &a.id).unwrap(), vec![it.id.clone()]);
    unmerge(&c, &m, |_| true, |_| true).unwrap();
    assert_eq!(
        entity(&c, &a.id).unwrap().unwrap().aliases,
        before_a.aliases
    );
    assert_eq!(entity(&c, &b.id).unwrap().unwrap(), before_b);
    assert_eq!(items_about(&c, &b.id).unwrap(), vec![it.id]);
    let me = set_self(&c, Scope::Account, "You", &[]).unwrap();
    assert!(matches!(
        merge(&c, &me.id, &a.id),
        Err(MemoryError::Invalid(_))
    ));
}

#[test]
fn nothing_is_added_while_memory_is_off() {
    let c = db();
    set_settings(
        &c,
        &Scope::Account,
        Settings {
            enabled: false,
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(matches!(
        observe(&c, &received("m1", dana(), true)),
        Err(MemoryError::Off)
    ));
    assert!(matches!(
        add_entity(&c, Scope::Account, EntityKind::Person, "Dana"),
        Err(MemoryError::Off)
    ));
    assert_eq!(count(&c, "memory_entities"), 0);
}

#[test]
fn removing_a_services_data_removes_what_its_mail_made() {
    let c = db();
    let mail = OriginId::mcp("gmail").unwrap();
    let mut m = received("m1", dana(), true);
    let stamp = dn_store::retention::stamp(&c, &mail).unwrap();
    m.origins = Origins::one(mail.clone(), stamp);
    observe(&c, &m).unwrap();
    let mine = add_entity(&c, Scope::Account, EntityKind::Person, "Ana Silva").unwrap();
    assert!(
        crate::origins_present(&c)
            .unwrap()
            .iter()
            .any(|(o, _)| *o == mail)
    );
    remove_by_origin(
        &c,
        &Removal::Revoke {
            origin: mail.clone(),
            up_to_generation: stamp.generation,
        },
    )
    .unwrap();
    assert_eq!(count(&c, "memory_entities"), 1);
    assert!(get_entity(&c, &mine.id).unwrap().is_some());
    assert_eq!(count(&c, "memory_aliases") + count(&c, "memory_links"), 0);
    // The revoked mail's content can't come back through a late observation.
    dn_store::retention::revoke(&c, &mail).unwrap();
    let mut late = received("m2", dana(), true);
    late.origins = m.origins.clone();
    assert!(matches!(
        observe(&c, &late),
        Err(MemoryError::OriginRemoved)
    ));
}

#[test]
fn delete_all_memories_takes_the_map_and_undo_brings_it_back() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    observe(
        &c,
        &received(
            "m2",
            party("dana@example.net", Some("Dana Ruiz"), None),
            true,
        ),
    )
    .unwrap();
    let (p, o) = works_at(&c);
    propose_link(&c, suggestion(&p, &o, false)).unwrap();
    let addon = add_entity(&c, Scope::Addon("mail".into()), EntityKind::Person, "Ana").unwrap();
    add_user(&c, Scope::Account, Kind::Fact, "you", "Likes tea", None).unwrap();
    let before: Vec<_> = list_entities(&c, &EntityFilter::default())
        .unwrap()
        .into_iter()
        .map(|e| entity(&c, &e.id).unwrap().unwrap())
        .collect();
    let gone = crate::delete_all_memories(&c).unwrap();
    assert_eq!(gone.items.len(), 1);
    let left = list_entities(&c, &EntityFilter::default()).unwrap();
    assert_eq!(left, vec![addon.clone()], "an add-on's own entities stay");
    assert!(pending_links(&c).unwrap().is_empty());
    assert!(merge_proposals(&c).unwrap().is_empty());
    let r = crate::restore_all(&c, &gone, |_| true, |_| true).unwrap();
    assert_eq!(r, crate::RestoredAll::default());
    let after: Vec<_> = list_entities(&c, &EntityFilter::default())
        .unwrap()
        .into_iter()
        .map(|e| entity(&c, &e.id).unwrap().unwrap())
        .collect();
    assert_eq!(after, before);
    assert_eq!(pending_links(&c).unwrap().len(), 1);
    assert_eq!(merge_proposals(&c).unwrap().len(), 1);
}

#[test]
fn undo_of_delete_all_keeps_what_the_person_removed_removed() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let l = active_links(&c, &p.id).unwrap().remove(0);
    remove_link(&c, &l.id).unwrap();
    let name = entity(&c, &p.id)
        .unwrap()
        .unwrap()
        .aliases
        .into_iter()
        .find(|a| a.kind == AliasKind::Name)
        .unwrap();
    remove_alias(&c, &name.id).unwrap();
    let addon = Scope::Addon("mail".into());
    let mut a = received("m9", party("x@example.com", None, None), true);
    a.scope = addon.clone();
    observe(&c, &a).unwrap();
    let x = matching_alias(&c, &addon, AliasKind::Email, "x@example.com")
        .unwrap()
        .remove(0);
    let xa = entity(&c, &x.id).unwrap().unwrap().aliases.remove(0);
    remove_alias(&c, &xa.id).unwrap();

    let gone = crate::delete_all_memories(&c).unwrap();
    assert_eq!(
        gone.removed.len(),
        2,
        "the link's and the name's, not the add-on's"
    );
    assert_eq!(count(&c, "memory_map_removed"), 1);
    let r = crate::restore_all(&c, &gone, |_| true, |_| true).unwrap();
    assert_eq!(r.map.left_out_removals, 0);
    assert_eq!(count(&c, "memory_map_removed"), 3);
    // Mail seen again doesn't relearn them: the link comes back only as a suggestion, and
    // the name stays removed.
    let o = observe(&c, &received("m2", dana(), true)).unwrap();
    assert!(
        o.refused
            .iter()
            .any(|r| r.what == Refusable::NameAlias && r.why == RefusedWhy::RemovedByYou)
    );
    assert!(active_links(&c, &p.id).unwrap().is_empty());
    assert_eq!(pending_links(&c).unwrap().len(), 1);
}

#[test]
fn undo_of_delete_all_leaves_out_a_removed_origins_records() {
    let c = db();
    let mail = OriginId::mcp("gmail").unwrap();
    let mut m = received("m1", dana(), true);
    m.origins = Origins::one(mail.clone(), dn_store::retention::stamp(&c, &mail).unwrap());
    observe(&c, &m).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let name = entity(&c, &p.id)
        .unwrap()
        .unwrap()
        .aliases
        .into_iter()
        .find(|a| a.kind == AliasKind::Name)
        .unwrap();
    remove_alias(&c, &name.id).unwrap();
    let gone = crate::delete_all_memories(&c).unwrap();
    dn_store::retention::revoke(&c, &mail).unwrap();
    let r = crate::restore_all(&c, &gone, |_| true, |_| true).unwrap();
    assert_eq!(r.map.left_out_removals, 1);
    assert_eq!(count(&c, "memory_map_removed"), 0);
}

#[test]
fn an_address_or_domain_names_one_entity_and_only_organisations_have_domains() {
    let c = db();
    observe(&c, &received("m1", dana(), true)).unwrap();
    let p = one(&c, AliasKind::Email, "d.ruiz@example.org");
    let other = add_entity(&c, Scope::Account, EntityKind::Person, "Jonas Weber").unwrap();
    match add_alias(&c, &other.id, AliasKind::Email, "D.Ruiz@example.org") {
        Err(e @ MemoryError::AliasTaken { .. }) => {
            assert_eq!(
                e.to_string(),
                "d.ruiz@example.org already belongs to Dana Ruiz"
            );
            if let MemoryError::AliasTaken { entity_id, .. } = e {
                assert_eq!(entity_id, p.id);
            }
        }
        other => panic!("{other:?}"),
    }
    let org = one(&c, AliasKind::Domain, "example.org");
    let second = add_entity(
        &c,
        Scope::Account,
        EntityKind::Organisation,
        "Example Group",
    )
    .unwrap();
    assert!(matches!(
        add_alias(&c, &second.id, AliasKind::Domain, "example.org"),
        Err(MemoryError::AliasTaken { entity_id, .. }) if entity_id == org.id
    ));
    for e in [
        &p,
        &add_entity(&c, Scope::Account, EntityKind::Project, "Found the company").unwrap(),
    ] {
        assert!(matches!(
            add_alias(&c, &e.id, AliasKind::Domain, "example.net"),
            Err(MemoryError::Invalid(_))
        ));
    }
    // Names may repeat; another scope is another map.
    add_alias(&c, &other.id, AliasKind::Name, "Dana Ruiz").unwrap();
    let elsewhere =
        add_entity(&c, Scope::Project("p1".into()), EntityKind::Person, "Dana").unwrap();
    add_alias(&c, &elsewhere.id, AliasKind::Email, "d.ruiz@example.org").unwrap();
}

#[test]
fn undo_waits_for_memory_and_needs_its_project() {
    let c = db();
    let p = add_entity(
        &c,
        Scope::Project("p1".into()),
        EntityKind::Person,
        "Dana Ruiz",
    )
    .unwrap();
    let held = delete_entity(&c, &p.id).unwrap();
    assert!(matches!(
        restore_entity(&c, &held, |_| true, |s| *s != Scope::Project("p1".into())),
        Err(MemoryError::ScopeGone(s)) if s == "project:p1"
    ));
    set_settings(
        &c,
        &Scope::Account,
        Settings {
            enabled: false,
            ..Settings::default()
        },
    )
    .unwrap();
    assert!(matches!(
        restore_entity(&c, &held, |_| true, |_| true),
        Err(MemoryError::Off)
    ));
    set_settings(&c, &Scope::Account, Settings::default()).unwrap();
    restore_entity(&c, &held, |_| true, |_| true).unwrap();
    // A merge's Undo checks the same, and leaves the merge as it was when refused.
    let q = add_entity(&c, Scope::Project("p1".into()), EntityKind::Person, "Dana").unwrap();
    let m = merge(&c, &q.id, &p.id).unwrap();
    assert!(matches!(
        unmerge(&c, &m, |_| true, |_| false),
        Err(MemoryError::ScopeGone(_))
    ));
    assert!(get_entity(&c, &q.id).unwrap().is_none());
    assert!(get_entity(&c, &p.id).unwrap().is_some());
    // Undo of Delete all leaves out what belonged to a deleted project, and restores the rest.
    let acc = add_entity(&c, Scope::Account, EntityKind::Person, "Ana Silva").unwrap();
    let gone = crate::delete_all_memories(&c).unwrap();
    let r = crate::restore_all(&c, &gone, |_| true, |s| *s == Scope::Account).unwrap();
    assert_eq!(r.map.left_out_entities, vec![p.id.clone()]);
    assert!(get_entity(&c, &acc.id).unwrap().is_some());
}

#[test]
fn commitment_links_read_from_the_entitys_side() {
    assert_eq!(LinkKind::OwesUser.as_str(), "owes");
    assert_eq!(LinkKind::OwedByUser.as_str(), "owed");
    assert_eq!(
        serde_json::to_string(&LinkKind::OwesUser).unwrap(),
        "\"owes_user\""
    );
    assert_eq!(
        serde_json::to_string(&LinkKind::OwedByUser).unwrap(),
        "\"owed_by_user\""
    );
}
