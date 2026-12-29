use super::*;
use rusqlite::Connection;

fn db() -> Connection {
    // With dn-store's tables: a tagged suggestion is checked against its revocations.
    let c = dn_store::open_in_memory(&[]).unwrap();
    for m in migrations() {
        c.execute_batch(m).unwrap();
    }
    c
}

fn msg(id: &str, conv: &str) -> Source {
    Source {
        kind: SourceKind::Message,
        ref_id: id.into(),
        conversation_id: Some(conv.into()),
        title: "Trip to Lisbon".into(),
        at: 1,
        quote: None,
    }
}

fn suggestion(scope: Scope, text: &str, third_party: bool, kind: Kind) -> Suggestion {
    Suggestion {
        scope,
        kind,
        subject: "you".into(),
        text: text.into(),
        third_party,
        created_by: "model:qwen3-8b@memory-extract-v1".into(),
        sources: vec![msg("m1", "c1")],
        origins: Default::default(),
    }
}

#[test]
fn scopes_round_trip_and_bad_ones_are_refused() {
    for s in [
        Scope::Account,
        Scope::Project("p1".into()),
        Scope::Addon("mail".into()),
    ] {
        assert_eq!(Scope::parse(&s.to_string()).unwrap(), s);
    }
    for bad in ["", "project:", "team:x", "Account"] {
        assert!(Scope::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn the_persons_own_memory_is_active_at_once_and_trusted_most() {
    let c = db();
    let it = add_user(
        &c,
        Scope::Account,
        Kind::Preference,
        "you",
        " Prefers metric units ",
        None,
    )
    .unwrap();
    assert_eq!(
        (it.status, it.trust, it.text.as_str()),
        (Status::Active, Trust::UserStated, "Prefers metric units")
    );
    assert!(add_user(&c, Scope::Account, Kind::Fact, "you", "  ", None).is_err());
    assert_eq!(list(&c, &Filter::default()).unwrap().len(), 1);
}

#[test]
fn inferred_memories_wait_unless_remembered_automatically_and_third_party_always_waits() {
    let c = db();
    let p = suggest(
        &c,
        suggestion(
            Scope::Account,
            "Likes window seats",
            false,
            Kind::Preference,
        ),
    )
    .unwrap();
    assert_eq!((p.status, p.trust), (Status::Pending, Trust::OwnContent));

    set_settings(
        &c,
        &Scope::Account,
        Settings {
            remember_automatically: true,
            ..Default::default()
        },
    )
    .unwrap();
    let a = suggest(
        &c,
        suggestion(Scope::Account, "Flies from Hamburg", false, Kind::Fact),
    )
    .unwrap();
    assert_eq!(a.status, Status::Active);
    // Someone else's content: always a pending claim, trust 0.
    let t = suggest(
        &c,
        suggestion(
            Scope::Account,
            "Alice says the review moved to Friday",
            true,
            Kind::Commitment,
        ),
    )
    .unwrap();
    assert_eq!(
        (t.status, t.trust, t.third_party),
        (Status::Pending, Trust::ThirdParty, true)
    );
    // …and never a preference, style or correction.
    for k in [
        Kind::Preference,
        Kind::Style,
        Kind::Correction,
        Kind::Project,
    ] {
        assert!(
            suggest(&c, suggestion(Scope::Account, "x", true, k)).is_err(),
            "{k:?}"
        );
    }
    // An inferred memory names its sources and model.
    let mut s = suggestion(Scope::Account, "x", false, Kind::Fact);
    s.sources.clear();
    assert!(suggest(&c, s).is_err());
    let mut s = suggestion(Scope::Account, "x", false, Kind::Fact);
    s.created_by = "user".into();
    assert!(suggest(&c, s).is_err());
}

#[test]
fn memory_off_adds_nothing_and_reads_nothing_but_the_list_stays() {
    let c = db();
    add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "you",
        "Lives in Lisbon",
        None,
    )
    .unwrap();
    set_settings(
        &c,
        &Scope::Account,
        Settings {
            enabled: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(matches!(
        add_user(&c, Scope::Account, Kind::Fact, "you", "x", None),
        Err(MemoryError::Off)
    ));
    assert!(matches!(
        suggest(&c, suggestion(Scope::Account, "x", false, Kind::Fact)),
        Err(MemoryError::Off)
    ));
    assert!(read_scopes(&c, None).unwrap().is_empty());
    assert!(read_scopes(&c, Some("p1")).unwrap().is_empty());
    assert_eq!(
        list(&c, &Filter::default()).unwrap().len(),
        1,
        "still listed and editable"
    );
}

#[test]
fn a_project_reads_the_account_only_with_use_account_on() {
    let c = db();
    assert_eq!(read_scopes(&c, None).unwrap(), [Scope::Account]);
    let p = Scope::Project("p1".into());
    assert_eq!(
        read_scopes(&c, Some("p1")).unwrap(),
        [p.clone(), Scope::Account]
    );
    set_settings(
        &c,
        &p,
        Settings {
            use_account: false,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        read_scopes(&c, Some("p1")).unwrap(),
        std::slice::from_ref(&p)
    );
    assert_eq!(write_scope(Some("p1")), p);
    assert_eq!(write_scope(None), Scope::Account);
}

#[test]
fn keep_dismiss_and_undo_move_suggestions_through_the_queue() {
    let c = db();
    let a = suggest(
        &c,
        suggestion(
            Scope::Account,
            "Likes window seats",
            false,
            Kind::Preference,
        ),
    )
    .unwrap();
    let b = suggest(
        &c,
        suggestion(Scope::Account, "Alice says hi", true, Kind::Fact),
    )
    .unwrap();
    assert_eq!(pending(&c).unwrap().len(), 2);
    let k = keep(&c, &a.id).unwrap();
    assert_eq!((k.status, k.trust), (Status::Active, Trust::UserConfirmed));
    assert!(keep(&c, &a.id).is_err(), "only a pending item is kept");
    dismiss(&c, &b.id).unwrap();
    assert!(pending(&c).unwrap().is_empty());
    undo_dismiss(&c, &b.id).unwrap();
    let kept = keep(&c, &b.id).unwrap();
    assert!(kept.third_party, "a kept claim stays a claim");
    let x = suggest(&c, suggestion(Scope::Account, "y", false, Kind::Fact)).unwrap();
    assert_eq!(dismiss_all(&c).unwrap(), [x.id]);
}

#[test]
fn an_edit_keeps_the_old_text_as_a_version_and_is_then_the_persons() {
    let c = db();
    let s = suggest(
        &c,
        suggestion(
            Scope::Project("p1".into()),
            "Alice says the review is on Friday",
            true,
            Kind::Fact,
        ),
    )
    .unwrap();
    let e = edit(
        &c,
        &s.id,
        Edit {
            text: "The review is on Friday".into(),
            kind: Kind::Commitment,
            subject: "Review".into(),
            scope: Scope::Account,
        },
    )
    .unwrap();
    assert_eq!(
        (e.status, e.trust, e.third_party, e.scope.clone()),
        (Status::Active, Trust::UserStated, false, Scope::Account)
    );
    let d = detail(&c, &s.id).unwrap().unwrap();
    assert_eq!(d.versions.len(), 1);
    assert_eq!(d.versions[0].text, "Alice says the review is on Friday");
    assert_eq!(d.versions[0].scope, Scope::Project("p1".into()));
    // An add-on's memory can't be moved out, or another's in.
    let a = add_user(&c, Scope::Addon("mail".into()), Kind::Fact, "x", "y", None).unwrap();
    assert!(
        edit(
            &c,
            &a.id,
            Edit {
                text: "y".into(),
                kind: Kind::Fact,
                subject: "x".into(),
                scope: Scope::Account
            }
        )
        .is_err()
    );
}

#[test]
fn search_filters_and_supersede() {
    let c = db();
    let a = add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "work",
        "Works at Contoso",
        None,
    )
    .unwrap();
    add_user(
        &c,
        Scope::Account,
        Kind::Preference,
        "you",
        "Prefers metric units",
        None,
    )
    .unwrap();
    let hits = list(
        &c,
        &Filter {
            query: Some("contoso".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(hits.len(), 1);
    assert!(
        list(
            &c,
            &Filter {
                query: Some("\" OR *".into()),
                ..Default::default()
            }
        )
        .is_ok(),
        "query text can't break the FTS syntax"
    );
    assert_eq!(
        list(
            &c,
            &Filter {
                kind: Some(Kind::Preference),
                ..Default::default()
            }
        )
        .unwrap()
        .len(),
        1
    );
    let b = add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "work",
        "Works at Fabrikam",
        None,
    )
    .unwrap();
    supersede(&c, &a.id, &b.id).unwrap();
    let old = get(&c, &a.id).unwrap().unwrap();
    assert_eq!(
        (old.status, old.superseded_by.as_deref()),
        (Status::Superseded, Some(b.id.as_str()))
    );
    assert!(old.valid_to.is_some());
    assert!(supersede(&c, &a.id, &b.id).is_err(), "only active ones");
}

#[test]
fn delete_restores_with_undo_and_delete_all_keeps_addon_memories() {
    let c = db();
    let a = add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "you",
        "Lives in Lisbon",
        Some(msg("m1", "c1")),
    )
    .unwrap();
    edit(
        &c,
        &a.id,
        Edit {
            text: "Lives in Porto".into(),
            kind: Kind::Fact,
            subject: "you".into(),
            scope: Scope::Account,
        },
    )
    .unwrap();
    let d = delete(&c, &a.id).unwrap();
    assert!(get(&c, &a.id).unwrap().is_none());
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM memory_tombstones", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        1
    );
    restore(&c, &d, |_| true).unwrap();
    let back = detail(&c, &a.id).unwrap().unwrap();
    // The chat message, and the edit that made it the person's.
    assert_eq!((back.sources.len(), back.versions.len()), (2, 1));
    assert_eq!(
        list(
            &c,
            &Filter {
                query: Some("porto".into()),
                ..Default::default()
            }
        )
        .unwrap()
        .len(),
        1,
        "searchable again"
    );
    assert_eq!(
        c.query_row("SELECT COUNT(*) FROM memory_tombstones", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );

    add_user(
        &c,
        Scope::Addon("mail".into()),
        Kind::Fact,
        "x",
        "Add-on note",
        None,
    )
    .unwrap();
    add_user(
        &c,
        Scope::Project("p1".into()),
        Kind::Fact,
        "x",
        "Project note",
        None,
    )
    .unwrap();
    assert_eq!(delete_all_memories(&c).unwrap().items.len(), 2);
    let left = list(&c, &Filter::default()).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].scope, Scope::Addon("mail".into()));
    assert_eq!(delete_addon(&c, "mail").unwrap(), 1);
    delete_all_local(&c).unwrap();
    assert!(export(&c).unwrap()["items"].as_array().unwrap().is_empty());
}

#[test]
fn forgetting_a_chat_deletes_only_items_left_without_a_source() {
    let c = db();
    let only = suggest(
        &c,
        suggestion(Scope::Account, "From chat 1 only", false, Kind::Fact),
    )
    .unwrap();
    let mut s = suggestion(Scope::Account, "From two chats", false, Kind::Fact);
    s.sources.push(msg("m9", "c2"));
    let both = suggest(&c, s).unwrap();
    let mine = add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "you",
        "Added in Settings",
        None,
    )
    .unwrap();
    let gone = forget(&c, Forget::Conversation("c1")).unwrap();
    assert_eq!(gone, std::slice::from_ref(&only.id));
    assert!(get(&c, &both.id).unwrap().is_some());
    assert!(
        get(&c, &mine.id).unwrap().is_some(),
        "no source, nothing to purge"
    );
    assert_eq!(
        forget(&c, Forget::Source(SourceKind::Message, "m9")).unwrap(),
        [both.id]
    );
}

#[test]
fn used_memories_are_recorded_per_message_and_deleted_ones_drop_out() {
    let c = db();
    let a = add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "you",
        "Lives in Lisbon",
        None,
    )
    .unwrap();
    let b = add_user(&c, Scope::Account, Kind::Fact, "you", "Has a cat", None).unwrap();
    record_used(
        &c,
        "msg1",
        "Weekly plan",
        &[(a.id.clone(), "retrieved"), (b.id.clone(), "profile")],
    )
    .unwrap();
    assert!(record_used(&c, "msg1", "x", &[(a.id.clone(), "guessed")]).is_err());
    let used = used_by(&c, "msg1").unwrap();
    assert_eq!(used.len(), 2);
    assert_eq!(used[0].0.last_used_in.as_deref(), Some("Weekly plan"));
    delete(&c, &b.id).unwrap();
    assert_eq!(used_by(&c, "msg1").unwrap().len(), 1);
}

#[test]
fn export_holds_every_item_with_sources_and_versions() {
    let c = db();
    add_user(
        &c,
        Scope::Account,
        Kind::Fact,
        "you",
        "Lives in Lisbon",
        Some(msg("m1", "c1")),
    )
    .unwrap();
    let e = export(&c).unwrap();
    assert_eq!(e["format"], "almend.memories.v1");
    assert_eq!(e["items"][0]["sources"][0]["title"], "Trip to Lisbon");
}

#[test]
fn undo_cant_bring_back_what_a_purge_removed_and_edits_survive_the_purge() {
    let c = db();
    let a = suggest(
        &c,
        suggestion(Scope::Account, "From chat 1", false, Kind::Fact),
    )
    .unwrap();
    let held = delete(&c, &a.id).unwrap();
    forget(&c, Forget::Conversation("c1")).unwrap();
    assert!(matches!(
        restore(&c, &held, |_| true),
        Err(MemoryError::SourcesGone)
    ));
    assert!(get(&c, &a.id).unwrap().is_none());
    // An item the person edited is theirs: deleting its chat keeps it.
    let b = suggest(
        &c,
        suggestion(Scope::Account, "Likes tea", false, Kind::Preference),
    )
    .unwrap();
    edit(
        &c,
        &b.id,
        Edit {
            text: "Likes green tea".into(),
            kind: Kind::Preference,
            subject: "you".into(),
            scope: Scope::Account,
        },
    )
    .unwrap();
    forget(&c, Forget::Conversation("c1")).unwrap();
    assert!(get(&c, &b.id).unwrap().is_some());
}

#[test]
fn an_item_cant_supersede_itself_or_move_between_add_ons_and_failures_leave_nothing_half_done() {
    let c = db();
    let a = add_user(&c, Scope::Account, Kind::Fact, "x", "y", None).unwrap();
    assert!(supersede(&c, &a.id, &a.id).is_err());
    let m = add_user(&c, Scope::Addon("mail".into()), Kind::Fact, "x", "y", None).unwrap();
    assert!(
        edit(
            &c,
            &m.id,
            Edit {
                text: "y".into(),
                kind: Kind::Fact,
                subject: "x".into(),
                scope: Scope::Addon("calendar".into())
            }
        )
        .is_err()
    );
    // A failed edit (empty text) leaves no version behind.
    assert!(
        edit(
            &c,
            &a.id,
            Edit {
                text: "  ".into(),
                kind: Kind::Fact,
                subject: "x".into(),
                scope: Scope::Account
            }
        )
        .is_err()
    );
    assert!(detail(&c, &a.id).unwrap().unwrap().versions.is_empty());
}

// ---- data origin (ADR-0022)

mod origin {
    use super::*;
    use dn_core::origin::{OriginId, Origins, Removal, Stamp};

    fn mail() -> OriginId {
        OriginId::mcp("gmail").unwrap()
    }

    fn stamped(generation: u32, first_at_ms: i64) -> Origins {
        Origins::one(
            mail(),
            Stamp {
                generation,
                first_at_ms,
            },
        )
    }

    /// A kept claim from the mail server's content.
    fn tagged(c: &Connection, text: &str, origins: Origins, src: &str) -> Item {
        let mut s = suggestion(Scope::Account, text, true, Kind::Fact);
        s.sources = vec![msg(src, "c1")];
        s.origins = origins;
        let it = suggest(c, s).unwrap();
        keep(c, &it.id).unwrap()
    }

    fn count(c: &Connection, sql: &str, id: &str) -> i64 {
        c.query_row(sql, [id], |r| r.get(0)).unwrap()
    }

    #[test]
    fn revoking_removes_the_item_everywhere_and_only_up_to_its_generation() {
        let c = db();
        let old = tagged(&c, "Alice: the lease ends in May", stamped(1, 100), "m1");
        let mine = add_user(
            &c,
            Scope::Account,
            Kind::Fact,
            "home",
            "I live in Lisbon",
            None,
        )
        .unwrap();
        record_used(&c, "msg1", "Chat", &[(old.id.clone(), "retrieved")]).unwrap();
        let revoke = |g| Removal::Revoke {
            origin: mail(),
            up_to_generation: g,
        };
        assert_eq!(
            remove_by_origin(&c, &revoke(0)).unwrap(),
            0,
            "a newer generation stays"
        );
        assert_eq!(remove_by_origin(&c, &revoke(1)).unwrap(), 1);
        assert!(get(&c, &old.id).unwrap().is_none());
        for table in [
            "memory_sources",
            "memory_versions",
            "memory_used",
            "memory_fts",
        ] {
            assert_eq!(
                count(
                    &c,
                    &format!("SELECT COUNT(*) FROM {table} WHERE item_id = ?1"),
                    &old.id
                ),
                0,
                "{table}"
            );
        }
        assert_eq!(
            count(
                &c,
                "SELECT COUNT(*) FROM memory_tombstones WHERE id = ?1",
                &old.id
            ),
            1,
            "a tombstone with only the id"
        );
        assert_eq!(
            count(
                &c,
                "SELECT COUNT(*) FROM memory_forgotten WHERE ref_id = ?1",
                "m1"
            ),
            1
        );
        assert!(
            get(&c, &mine.id).unwrap().is_some(),
            "untagged content stays"
        );
        assert_eq!(remove_by_origin(&c, &revoke(1)).unwrap(), 0, "idempotent");
    }

    #[test]
    fn expiry_includes_the_exact_age_and_mixed_rows_go_with_either_origin() {
        let c = db();
        let a = tagged(&c, "Alice: invoice due", stamped(1, 1_000), "m1");
        let other = OriginId::plugin("notes").unwrap();
        let both = stamped(1, 5_000).union(&Origins::one(
            other.clone(),
            Stamp {
                generation: 1,
                first_at_ms: 9_000,
            },
        ));
        let b = tagged(&c, "Bob: notes say Friday", both, "m2");
        let expire = |origin: &OriginId, before_ms| Removal::Expire {
            origin: origin.clone(),
            before_ms,
        };
        assert_eq!(remove_by_origin(&c, &expire(&mail(), 999)).unwrap(), 0);
        assert_eq!(
            remove_by_origin(&c, &expire(&mail(), 1_000)).unwrap(),
            1,
            "<="
        );
        assert!(get(&c, &a.id).unwrap().is_none());
        assert_eq!(remove_by_origin(&c, &expire(&other, 9_000)).unwrap(), 1);
        assert!(get(&c, &b.id).unwrap().is_none(), "one origin is enough");
    }

    #[test]
    fn an_edit_keeps_the_origins_and_undo_cant_bring_a_removed_item_back() {
        let c = db();
        let it = tagged(&c, "Alice: the lease ends in May", stamped(1, 1), "m1");
        let edited = edit(
            &c,
            &it.id,
            Edit {
                text: "The lease ends in May".into(),
                kind: Kind::Fact,
                subject: "lease".into(),
                scope: Scope::Account,
            },
        )
        .unwrap();
        assert!(!edited.third_party && edited.trust == Trust::UserStated);
        assert_eq!(
            edited.origins,
            stamped(1, 1),
            "the person's edit keeps the origin"
        );
        // In the profile now (the person's words), and the profile says where it came from.
        let p = crate::read::profile(&c, &[Scope::Account], 10_000.0, |t| t.len() as f64)
            .unwrap()
            .unwrap();
        assert_eq!(p.origins, stamped(1, 1));
        // Deleted for Undo, then the origin is revoked meanwhile.
        let held = delete(&c, &it.id).unwrap();
        assert_eq!(
            held.detail.item.origins,
            stamped(1, 1),
            "the app sees it on the copy"
        );
        let removal = Removal::Revoke {
            origin: mail(),
            up_to_generation: 1,
        };
        remove_by_origin(&c, &removal).unwrap();
        // Undo: the app answers from what was removed meanwhile (design §2.4). The edit's
        // settings source would otherwise let it back in.
        assert!(held.detail.item.origins.matches(&removal));
        assert!(matches!(
            restore(&c, &held, |o| !o.matches(&removal)),
            Err(MemoryError::OriginRemoved)
        ));
        assert!(get(&c, &it.id).unwrap().is_none(), "nothing came back");
    }

    #[test]
    fn a_superseded_item_stays_superseded_when_its_successor_is_removed() {
        let c = db();
        let older = add_user(
            &c,
            Scope::Account,
            Kind::Fact,
            "lease",
            "Lease ends in April",
            None,
        )
        .unwrap();
        let newer = tagged(&c, "Alice: the lease ends in May", stamped(1, 1), "m1");
        supersede(&c, &older.id, &newer.id).unwrap();
        remove_by_origin(
            &c,
            &Removal::Revoke {
                origin: mail(),
                up_to_generation: 1,
            },
        )
        .unwrap();
        let o = get(&c, &older.id).unwrap().unwrap();
        assert_eq!(
            o.status,
            Status::Superseded,
            "nothing comes back on its own"
        );
        assert_eq!(o.superseded_by, None, "and nothing points at a gone item");
    }

    #[test]
    fn a_tagged_suggestion_must_be_a_claim_and_origins_present_reports_the_oldest() {
        let c = db();
        let mut s = suggestion(Scope::Account, "the lease ends in May", false, Kind::Fact);
        s.origins = stamped(1, 1);
        assert!(matches!(suggest(&c, s), Err(MemoryError::Invalid(_))));
        tagged(&c, "Alice: a", stamped(3, 50), "m1");
        tagged(&c, "Alice: b", stamped(2, 70), "m2");
        let present = origins_present(&c).unwrap();
        assert_eq!(
            present,
            vec![(
                mail(),
                Stamp {
                    generation: 2,
                    first_at_ms: 50
                }
            )]
        );
    }

    /// Extraction that read mail before a revocation and stores after it: refused, so the
    /// claim never comes back; the next generation (after a reconnect) is kept.
    #[test]
    fn a_suggestion_from_a_revoked_generation_is_refused() {
        let c = db();
        let before = dn_store::retention::stamp(&c, &mail()).unwrap();
        dn_store::retention::revoke(&c, &mail()).unwrap();
        let mut s = suggestion(
            Scope::Account,
            "Alice: the lease ends in May",
            true,
            Kind::Fact,
        );
        s.origins = Origins::one(mail(), before);
        assert!(matches!(suggest(&c, s), Err(MemoryError::OriginRemoved)));
        assert_eq!(
            count(
                &c,
                "SELECT COUNT(*) FROM memory_items WHERE text LIKE ?1",
                "%lease%"
            ),
            0
        );
        let mut s = suggestion(
            Scope::Account,
            "Alice: the lease ends in May",
            true,
            Kind::Fact,
        );
        s.origins = Origins::one(mail(), dn_store::retention::stamp(&c, &mail()).unwrap());
        assert!(suggest(&c, s).is_ok());
    }

    #[test]
    fn the_seed_seam_fills_every_text_column_and_removal_clears_it() {
        let c = db();
        let sentinel = "SENTINEL-7f3a";
        seed_sentinel_for_tests(&c, &mail(), sentinel).unwrap();
        let hits = |c: &Connection| -> i64 {
            [
                "SELECT COUNT(*) FROM memory_items WHERE subject LIKE ?1 OR text LIKE ?1",
                "SELECT COUNT(*) FROM memory_versions WHERE subject LIKE ?1 OR text LIKE ?1",
                "SELECT COUNT(*) FROM memory_sources WHERE title LIKE ?1",
                "SELECT COUNT(*) FROM memory_fts WHERE subject LIKE ?1 OR text LIKE ?1",
            ]
            .iter()
            .map(|q| count(c, q, &format!("%{sentinel}%")))
            .sum()
        };
        assert_eq!(hits(&c), 4, "one row in each of the four tables");
        remove_by_origin(
            &c,
            &Removal::Revoke {
                origin: mail(),
                up_to_generation: 0,
            },
        )
        .unwrap();
        assert_eq!(hits(&c), 0);
        assert_eq!(
            count(
                &c,
                "SELECT COUNT(*) FROM memory_used WHERE message_id = ?1",
                "seed"
            ),
            0
        );
        // Every memory table, FTS shadow tables included, holds no trace of it.
        let tables: Vec<String> = c
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'memory%'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        for t in tables {
            let cols: Vec<String> = c
                .prepare(&format!("SELECT name FROM pragma_table_info('{t}')"))
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            for col in cols {
                let n: i64 = c
                    .query_row(
                        &format!(
                            "SELECT COUNT(*) FROM \"{t}\" WHERE instr(CAST(\"{col}\" AS BLOB), CAST('sentinel' AS BLOB)) > 0 \
                             OR instr(CAST(\"{col}\" AS BLOB), CAST('SENTINEL' AS BLOB)) > 0"
                        ),
                        [],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                assert_eq!(n, 0, "{t}.{col}");
            }
        }
    }
}

#[test]
fn deleting_a_memory_leaves_no_words_in_the_search_index_shadow_tables() {
    let c = db();
    let it = add_user(&c, Scope::Account, Kind::Fact, "pin", "zqxsecret pin", None).unwrap();
    add_user(&c, Scope::Account, Kind::Fact, "other", "other words", None).unwrap();
    delete(&c, &it.id).unwrap();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM memory_fts_data WHERE instr(block, CAST('zqxsecret' AS BLOB)) > 0",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 0);
}

/// An add-on's own memory (ADR-0013 §5): its items only, tagged with its origin, gone with
/// their chats, with the add-on, and never in the person's profile or recall.
mod addon {
    use super::*;
    use dn_core::origin::{OriginId, Origins};

    fn own(c: &Connection, addon: &str) -> Origins {
        let o = OriginId::plugin(addon).unwrap();
        Origins::one(o.clone(), dn_store::retention::stamp(c, &o).unwrap())
    }

    #[test]
    fn an_addon_reaches_only_its_own_items() {
        let c = db();
        let a = addon_add(
            &c,
            "mailer",
            "Weekly digest goes out on Mondays",
            &["c1".into()],
            own(&c, "mailer"),
        )
        .unwrap();
        assert_eq!(a.scope, Scope::Addon("mailer".into()));
        assert_eq!(a.created_by, "addon:mailer");
        let b = addon_add(&c, "notes", "Notes sync at night", &[], own(&c, "notes")).unwrap();
        let mine = add_user(
            &c,
            Scope::Account,
            Kind::Fact,
            "home",
            "I live in Lisbon",
            None,
        )
        .unwrap();
        let listed = addon_list(&c, "mailer").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0.id, a.id);
        assert_eq!(listed[0].1, ["c1"]);
        for id in [&b.id, &mine.id] {
            assert!(matches!(
                addon_update(&c, "mailer", id, "x"),
                Err(MemoryError::NotFound(_))
            ));
            assert!(matches!(
                addon_delete(&c, "mailer", id),
                Err(MemoryError::NotFound(_))
            ));
        }
        assert_eq!(get(&c, &mine.id).unwrap().unwrap().text, "I live in Lisbon");
        let u = addon_update(&c, "mailer", &a.id, "Digest on Tuesdays").unwrap();
        assert_eq!(u.text, "Digest on Tuesdays");
        assert_eq!(u.scope, Scope::Addon("mailer".into()), "stays the add-on's");
        assert!(matches!(
            addon_update(&c, "mailer", &a.id, "  "),
            Err(MemoryError::Invalid(_))
        ));
        addon_delete(&c, "mailer", &a.id).unwrap();
        assert!(get(&c, &a.id).unwrap().is_none());
        assert!(addon_list(&c, "mailer").unwrap().is_empty());
        assert_eq!(addon_list(&c, "notes").unwrap().len(), 1);
    }

    #[test]
    fn writes_are_checked_capped_and_never_name_a_purged_chat() {
        let c = db();
        forget(&c, Forget::Conversation("gone")).unwrap();
        assert!(matches!(
            addon_add(&c, "mailer", "x", &["gone".into()], own(&c, "mailer")),
            Err(MemoryError::Invalid(_))
        ));
        let long = "x".repeat(MAX_ADDON_TEXT + 1);
        assert!(matches!(
            addon_add(&c, "mailer", &long, &[], own(&c, "mailer")),
            Err(MemoryError::Invalid(_))
        ));
        let it = addon_add(&c, "mailer", "ok", &[], own(&c, "mailer")).unwrap();
        assert!(matches!(
            addon_update(&c, "mailer", &it.id, &long),
            Err(MemoryError::Invalid(_))
        ));
        for i in 1..MAX_ADDON_ITEMS {
            addon_add(&c, "mailer", &format!("item {i}"), &[], own(&c, "mailer")).unwrap();
        }
        assert!(matches!(
            addon_add(&c, "mailer", "one too many", &[], own(&c, "mailer")),
            Err(MemoryError::Invalid(_))
        ));
        assert!(
            addon_add(
                &c,
                "notes",
                "another add-on's own cap",
                &[],
                own(&c, "notes")
            )
            .is_ok()
        );
        // An update after the add-on's origin was revoked is refused.
        dn_store::retention::revoke(&c, &OriginId::plugin("mailer").unwrap()).unwrap();
        assert!(matches!(
            addon_update(&c, "mailer", &it.id, "late"),
            Err(MemoryError::OriginRemoved)
        ));
        // And while memory is off.
        let n = addon_add(&c, "notes", "n", &[], own(&c, "notes")).unwrap();
        set_settings(
            &c,
            &Scope::Account,
            Settings {
                enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(matches!(
            addon_update(&c, "notes", &n.id, "x"),
            Err(MemoryError::Off)
        ));
    }

    #[test]
    fn addon_items_never_reach_the_persons_profile_or_recall() {
        let c = db();
        addon_add(&c, "mailer", "Lisbon trip booked", &[], own(&c, "mailer")).unwrap();
        let scopes = read_scopes(&c, None).unwrap();
        assert!(!scopes.iter().any(|s| matches!(s, Scope::Addon(_))));
        assert!(
            search_ranked_in(&c, "Lisbon", &scopes, 10)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn items_go_with_their_chats_with_the_addon_and_when_memory_is_off_none_are_added() {
        let c = db();
        let one = addon_add(
            &c,
            "mailer",
            "From chat one",
            &["c1".into()],
            own(&c, "mailer"),
        )
        .unwrap();
        let two = addon_add(
            &c,
            "mailer",
            "From chats one and two",
            &["c1".into(), "c2".into()],
            own(&c, "mailer"),
        )
        .unwrap();
        let none = addon_add(&c, "mailer", "From no chat", &[], own(&c, "mailer")).unwrap();
        forget(&c, Forget::Conversation("c1")).unwrap();
        assert!(
            get(&c, &one.id).unwrap().is_none(),
            "its only chat was purged"
        );
        assert!(get(&c, &two.id).unwrap().is_some(), "still from chat two");
        assert!(get(&c, &none.id).unwrap().is_some());
        // Revoking the add-on removes all of its items.
        let removal =
            dn_store::retention::revoke(&c, &OriginId::plugin("mailer").unwrap()).unwrap();
        assert_eq!(remove_by_origin(&c, &removal).unwrap(), 2);
        assert!(addon_list(&c, "mailer").unwrap().is_empty());
        // Content stamped before the revocation can't come back.
        let stale = Origins::one(
            OriginId::plugin("mailer").unwrap(),
            dn_core::origin::Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        assert!(matches!(
            addon_add(&c, "mailer", "late", &[], stale),
            Err(MemoryError::OriginRemoved)
        ));
        // Memory off: nothing is added.
        set_settings(
            &c,
            &Scope::Account,
            Settings {
                enabled: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(matches!(
            addon_add(&c, "mailer", "x", &[], own(&c, "mailer")),
            Err(MemoryError::Off)
        ));
        // Removing the add-on: delete_addon clears what's left.
        assert_eq!(delete_addon(&c, "mailer").unwrap(), 0);
    }
}

#[test]
fn an_edit_records_when_and_export_and_undo_keep_it() {
    let c = db();
    let it = suggest(
        &c,
        suggestion(
            Scope::Account,
            "Flies from Hamburg",
            false,
            Kind::Preference,
        ),
    )
    .unwrap();
    assert_eq!(it.edited_at, None);
    let e = edit(
        &c,
        &it.id,
        Edit {
            text: "Flies from Bremen".into(),
            kind: Kind::Preference,
            subject: "you".into(),
            scope: Scope::Account,
        },
    )
    .unwrap();
    assert_eq!(e.edited_at, Some(e.updated_at));
    let exported = export(&c).unwrap();
    assert_eq!(exported["items"][0]["item"]["edited_at"], e.updated_at);
    let d = delete(&c, &it.id).unwrap();
    restore(&c, &d, |_| true).unwrap();
    assert_eq!(get(&c, &it.id).unwrap().unwrap().edited_at, e.edited_at);
}

#[test]
fn a_database_from_before_the_edit_date_migrates_and_its_memories_read_as_never_edited() {
    let c = dn_store::open_in_memory(&[]).unwrap();
    let all = migrations();
    for m in &all[..all.len() - 1] {
        c.execute_batch(m).unwrap();
    }
    c.execute(
        "INSERT INTO memory_items (id, scope, kind, subject, text, status, trust, third_party, \
         created_by, valid_from, created_at, updated_at) \
         VALUES ('old', 'account', 'fact', 'you', 'Lives in Graz', 'active', 3, 0, 'user', 1, 1, 1)",
        [],
    )
    .unwrap();
    c.execute_batch(all[all.len() - 1]).unwrap();
    let it = get(&c, "old").unwrap().unwrap();
    assert_eq!(it.edited_at, None);
    assert_eq!(it.text, "Lives in Graz");
}

#[test]
fn the_source_check_finds_changed_or_gone_and_never_flags_the_persons_own() {
    let quoted = |text: &str| Source {
        quote: Some(Quote {
            text: text.into(),
            start: 0,
            end: text.chars().count() as u32,
        }),
        ..msg("m1", "c1")
    };
    fn now(
        m1: Option<&'static str>,
    ) -> impl FnMut(&Source) -> std::result::Result<Option<String>, ()> {
        move |s| {
            Ok(if s.ref_id == "m1" {
                m1.map(str::to_owned)
            } else {
                Some("other".into())
            })
        }
    }
    let src = [quoted("I fly from Hamburg"), msg("m2", "c1")];
    // The message still has the words (as whole words, after the same normalisation).
    let still = now(Some("Well, I fly from Hamburg."));
    assert_eq!(check_sources(&src, still), Ok(SourceCheck::Found));
    // Edited away, or redacted (the caller gives empty text): Source changed.
    assert_eq!(
        check_sources(&src, now(Some("I fly from Bremen"))),
        Ok(SourceCheck::Changed)
    );
    assert_eq!(check_sources(&src, now(Some(""))), Ok(SourceCheck::Changed));
    // Removed by Regenerate or an edit: Source gone, even with another message left.
    assert_eq!(check_sources(&src, now(None)), Ok(SourceCheck::Gone));
    // Several quoted sources: any that still has its words is enough.
    let two = [
        quoted("I fly from Hamburg"),
        Source {
            ref_id: "m2".into(),
            ..quoted("I fly from Hamburg")
        },
    ];
    // m1 gone or edited, m2 still has the words.
    let m2_has = |m1: Option<&'static str>| {
        move |s: &Source| -> std::result::Result<Option<String>, ()> {
            let id = s.ref_id.as_str();
            Ok(if id == "m1" {
                m1.map(str::to_owned)
            } else {
                Some("So I fly from Hamburg.".into())
            })
        }
    };
    assert_eq!(check_sources(&two, m2_has(None)), Ok(SourceCheck::Found));
    assert_eq!(
        check_sources(&two, m2_has(Some("I fly from Bremen"))),
        Ok(SourceCheck::Found)
    );
    let neither = |s: &Source| -> std::result::Result<Option<String>, ()> {
        let id = s.ref_id.as_str();
        Ok((id == "m1").then(|| "I fly from Bremen".to_owned()))
    };
    assert_eq!(check_sources(&two, neither), Ok(SourceCheck::Changed));
    // Without a quote (made before quotes were kept): gone only when every message is.
    let old = [msg("m1", "c1"), msg("m2", "c1")];
    assert_eq!(check_sources(&old, now(None)), Ok(SourceCheck::Found));
    let none = |_: &Source| -> std::result::Result<Option<String>, ()> { Ok(None) };
    assert_eq!(check_sources(&old, none), Ok(SourceCheck::Gone));
    // ... and a redacted one (empty text) doesn't count as found.
    let redacted = |s: &Source| -> std::result::Result<Option<String>, ()> {
        let id = s.ref_id.as_str();
        Ok((id == "m1").then(String::new))
    };
    assert_eq!(check_sources(&old, redacted), Ok(SourceCheck::Changed));
    // Edited, kept or added by the person: never flagged.
    let mut mine = src.to_vec();
    mine.push(Source {
        kind: SourceKind::Settings,
        ref_id: "edit:x".into(),
        conversation_id: None,
        title: "Edited by you".into(),
        at: 1,
        quote: None,
    });
    assert_eq!(check_sources(&mine, none), Ok(SourceCheck::Found));
    // A lookup that fails is an error, not a verdict.
    let broken = |_: &Source| -> std::result::Result<Option<String>, &str> { Err("disk") };
    assert_eq!(check_sources(&src, broken), Err("disk"));
}

#[test]
fn keeping_a_flagged_memory_clears_its_quote_and_makes_it_the_persons() {
    let c = db();
    let mut s = suggestion(Scope::Account, "Flies from Hamburg", false, Kind::Fact);
    s.sources[0].quote = Some(Quote {
        text: "I fly from Hamburg".into(),
        start: 0,
        end: 18,
    });
    let it = suggest(&c, s).unwrap();
    keep(&c, &it.id).unwrap();
    let gone = |_: &Source| -> std::result::Result<Option<String>, String> { Ok(None) };
    let there = |_: &Source| -> std::result::Result<Option<String>, String> {
        Ok(Some("I fly from Hamburg".into()))
    };
    // Its words are still there: nothing to keep, and the quote stays.
    assert!(matches!(
        keep_source(&c, &it.id, there),
        Err(MemoryError::Invalid(_))
    ));
    assert!(
        detail(&c, &it.id).unwrap().unwrap().sources[0]
            .quote
            .is_some()
    );
    // A redacted message takes its quote with it; the source stays.
    assert_eq!(quoted_message_sources(&c).unwrap().len(), 1);
    assert!(!clear_quote(&c, &it.id, "nope").unwrap());
    assert!(
        clear_quote(
            &c,
            &it.id,
            &detail(&c, &it.id).unwrap().unwrap().sources[0].ref_id
        )
        .unwrap()
    );
    assert!(quoted_message_sources(&c).unwrap().is_empty());
    assert_eq!(detail(&c, &it.id).unwrap().unwrap().sources.len(), 1);
    let kept = keep_source(&c, &it.id, gone).unwrap();
    assert_eq!(kept.status, Status::Active);
    let d = detail(&c, &it.id).unwrap().unwrap();
    assert!(d.sources.iter().all(|s| s.quote.is_none()));
    assert!(
        d.sources
            .iter()
            .any(|s| s.kind == SourceKind::Settings && s.ref_id == format!("kept:{}", it.id))
    );
    assert_eq!(check_sources(&d.sources, gone), Ok(SourceCheck::Found));
    // Kept when the chat it came from is deleted, like an edited memory.
    forget(&c, Forget::Conversation("c1")).unwrap();
    assert!(get(&c, &it.id).unwrap().is_some());
    // A suggestion that wasn't kept yet can't skip the queue this way.
    let p = suggest(
        &c,
        suggestion(Scope::Account, "Likes tea", false, Kind::Preference),
    )
    .unwrap();
    assert!(matches!(
        keep_source(&c, &p.id, gone),
        Err(MemoryError::Invalid(_))
    ));
    assert!(matches!(
        keep_source(&c, "nope", gone),
        Err(MemoryError::NotFound(_))
    ));
}
