use super::*;
use crate::aggregate::{Filter, FilterOp, Op};

fn revenue() -> Body {
    Body {
        name: "Revenue".into(),
        synonyms: vec!["sales".into(), "turnover".into()],
        description: Some("Money from orders, after refunds.".into()),
        target: Target::Metric {
            file: "orders.csv".into(),
            query: MetricQuery {
                op: Op::Sum,
                measure: Some("amount".into()),
                filters: vec![Filter {
                    column: "status".into(),
                    op: FilterOp::IsNot,
                    value: "refund".into(),
                }],
            },
        },
        status: Status::Confirmed,
        set_by: SetBy::Person,
        set_at_ms: 1_764_581_400_000,
        source: Source::Correction {
            conversation: Id::new(),
            message: Id::new(),
            quote: "revenue excludes refunds".into(),
        },
    }
}

fn customer() -> Body {
    Body {
        name: "Customer".into(),
        synonyms: vec!["client".into(), "account".into()],
        description: None,
        target: Target::Term {
            column: Some(ColumnRef {
                file: "orders.csv".into(),
                column: "customer_name".into(),
            }),
        },
        status: Status::Confirmed,
        set_by: SetBy::Person,
        set_at_ms: 1_764_320_000_000,
        source: Source::Added,
    }
}

fn join() -> Body {
    Body {
        name: "Orders to customers".into(),
        synonyms: vec![],
        description: None,
        target: Target::Join {
            from: ColumnRef {
                file: "orders.csv".into(),
                column: "cust_id".into(),
            },
            to: ColumnRef {
                file: "customers.csv".into(),
                column: "id".into(),
            },
        },
        status: Status::Draft,
        set_by: SetBy::Person,
        set_at_ms: 1_764_320_100_000,
        source: Source::Added,
    }
}

const ORDERS: &[u8] = b"order_id,cust_id,customer_name,amount,status,ordered_on\n\
1,7,Ana,10.50,paid,2026-10-02\n\
2,7,Ana,4.00,refund,2026-10-03\n\
3,9,Ben,20.00,paid,2026-11-01\n";

fn orders() -> FileColumns {
    let t = crate::read("orders.csv", ORDERS, &crate::Limits::default())
        .unwrap()
        .remove(0);
    FileColumns::of("orders.csv", &t)
}

#[test]
fn a_metric_reads_in_plain_words() {
    assert_eq!(
        revenue().words(),
        "Sum of amount in orders.csv, where status is not refund"
    );
    assert_eq!(
        customer().words(),
        "also client, account; the customer_name column in orders.csv"
    );
    assert_eq!(
        join().words(),
        "orders.csv cust_id matches customers.csv id"
    );
}

#[test]
fn texts_are_cleaned_and_limits_refuse_rather_than_cut() {
    let b = Body {
        name: "  Rev\u{202E}enue\u{200B}\n".into(),
        synonyms: vec!["sales".into(), "SALES".into(), " ".into()],
        ..revenue()
    };
    let c = b.cleaned().unwrap();
    assert_eq!(c.name, "Revenue");
    assert_eq!(c.synonyms, ["sales"], "duplicates and blanks go");

    for bad in [
        Body {
            name: " ".into(),
            ..revenue()
        },
        Body {
            name: "x".repeat(MAX_NAME + 1),
            ..revenue()
        },
        Body {
            synonyms: vec!["s".into(); MAX_SYNONYMS + 1],
            ..revenue()
        },
        Body {
            description: Some("d".repeat(MAX_TEXT + 1)),
            ..revenue()
        },
        Body {
            target: Target::Metric {
                file: "orders.csv".into(),
                query: MetricQuery {
                    op: Op::Sum,
                    measure: None,
                    filters: vec![],
                },
            },
            ..revenue()
        },
        Body {
            target: Target::Join {
                from: ColumnRef {
                    file: "a.csv".into(),
                    column: "x".into(),
                },
                to: ColumnRef {
                    file: "A.CSV".into(),
                    column: "y".into(),
                },
            },
            ..join()
        },
    ] {
        assert!(bad.cleaned().is_err(), "{bad:?}");
    }
}

#[test]
fn a_definition_fits_or_says_why_not() {
    let files = [orders()];
    assert_eq!(revenue().fit(&files), Fit::Usable);
    assert_eq!(customer().fit(&files), Fit::Usable);

    let typo = Body {
        target: Target::Metric {
            file: "orders.csv".into(),
            query: MetricQuery {
                op: Op::Sum,
                measure: Some("amout".into()),
                filters: vec![],
            },
        },
        ..revenue()
    };
    let Fit::Unusable(why) = typo.fit(&files) else {
        panic!()
    };
    assert!(
        why.contains("no column \"amout\"") && why.contains("amount"),
        "{why}"
    );

    let text_sum = Body {
        target: Target::Metric {
            file: "orders.csv".into(),
            query: MetricQuery {
                op: Op::Sum,
                measure: Some("status".into()),
                filters: vec![],
            },
        },
        ..revenue()
    };
    assert!(matches!(text_sum.fit(&files), Fit::Unusable(w) if w.contains("number column")));

    let bad_date = Body {
        target: Target::Metric {
            file: "orders.csv".into(),
            query: MetricQuery {
                op: Op::Count,
                measure: None,
                filters: vec![Filter {
                    column: "ordered_on".into(),
                    op: FilterOp::AtLeast,
                    value: "last month".into(),
                }],
            },
        },
        ..revenue()
    };
    assert!(matches!(bad_date.fit(&files), Fit::Unusable(w) if w.contains("date column")));

    let other_file = Body {
        target: Target::Metric {
            file: "returns.csv".into(),
            query: MetricQuery {
                op: Op::Count,
                measure: None,
                filters: vec![],
            },
        },
        ..revenue()
    };
    assert!(matches!(other_file.fit(&files), Fit::Unusable(w) if w.contains("isn't one of")));

    // In a fact sheet for orders.csv, a join's other side isn't checked.
    assert_eq!(join().fit_in(&files, Some("orders.csv")), Fit::Usable);
    assert!(matches!(join().fit(&files), Fit::Unusable(_)));
}

#[test]
fn a_metric_runs_as_defined_and_a_call_can_only_narrow_it() {
    let d = Definition {
        id: Id::new(),
        body: revenue(),
        versions: vec![],
    };
    let extra = [Filter {
        column: "ordered_on".into(),
        op: FilterOp::Is,
        value: "2026-10".into(),
    }];
    let q = d
        .metric_query(None, None, &extra, Some("customer_name".into()))
        .unwrap();
    assert_eq!(q.op, Op::Sum);
    assert_eq!(q.measure.as_deref(), Some("amount"));
    assert_eq!(
        q.filters.len(),
        2,
        "the definition's filter, then the call's"
    );
    assert_eq!(q.filters[0].value, "refund");
    assert_eq!(q.group_by.as_deref(), Some("customer_name"));

    assert!(
        d.metric_query(Some(Op::Mean), None, &[], None)
            .unwrap_err()
            .contains("leave out `op`")
    );
    assert!(
        d.metric_query(None, Some("order_id"), &[], None)
            .unwrap_err()
            .contains("leave out `measure`")
    );
    assert!(
        d.metric_query(Some(Op::Sum), Some("AMOUNT"), &[], None)
            .is_ok(),
        "the same, said again"
    );
    let t = Definition {
        id: Id::new(),
        body: customer(),
        versions: vec![],
    };
    assert!(t.metric_query(None, None, &[], None).is_err());
}

#[test]
fn the_fact_sheet_section_lists_whats_about_the_file() {
    let defs = vec![
        Definition {
            id: Id::new(),
            body: revenue(),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: customer(),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: join(),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: Body {
                name: "Average order".into(),
                target: Target::Metric {
                    file: "orders.csv".into(),
                    query: MetricQuery {
                        op: Op::Mean,
                        measure: Some("total".into()),
                        filters: vec![],
                    },
                },
                ..revenue()
            },
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: Body {
                name: "Returns".into(),
                target: Target::Metric {
                    file: "returns.csv".into(),
                    query: MetricQuery {
                        op: Op::Count,
                        measure: None,
                        filters: vec![],
                    },
                },
                ..revenue()
            },
            versions: vec![],
        },
    ];
    let s = section(&defs, "orders.csv", &[orders()]).unwrap();
    assert!(
        s.contains("D1 \"Average order\" (metric, confirmed): not usable:"),
        "{s}"
    );
    assert!(
        s.contains("\"Customer\" (term, confirmed): also client, account"),
        "{s}"
    );
    assert!(
        s.contains(
            "\"Orders to customers\" (join, draft): orders.csv cust_id matches customers.csv id"
        ),
        "{s}"
    );
    assert!(s.contains("\"Revenue\" (metric, confirmed): Sum of amount in orders.csv, where status is not refund. Meaning: Money from orders"), "{s}");
    assert!(!s.contains("Returns"), "another file's metric isn't listed");
    assert!(section(&defs[4..], "orders.csv", &[orders()]).is_none());
}

fn db() -> rusqlite::Connection {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    for m in store::migrations() {
        c.execute_batch(m).unwrap();
    }
    c
}

#[test]
fn the_store_keeps_versions_names_and_projects_apart() {
    let mut c = db();
    let (p, other) = (Id::new(), Id::new());
    let r = store::add(&mut c, p, &revenue(), 100).unwrap();
    assert_eq!(r.body.set_at_ms, 100, "set when saved");
    store::add(&mut c, other, &revenue(), 100).unwrap();
    assert!(matches!(
        store::add(
            &mut c,
            p,
            &Body {
                name: "REVENUE".into(),
                ..customer()
            },
            101
        ),
        Err(store::StoreError::Duplicate(_))
    ));

    // An edit keeps the old one; confirming a draft is a change too.
    let edited = store::edit(
        &mut c,
        p,
        r.id,
        &Body {
            description: Some("Net of refunds.".into()),
            status: Status::Draft,
            ..revenue()
        },
        200,
    )
    .unwrap();
    assert_eq!(edited.versions.len(), 1);
    assert_eq!(
        edited.versions[0].description.as_deref(),
        Some("Money from orders, after refunds.")
    );
    let confirmed = store::set_status(&mut c, p, r.id, Status::Confirmed, 300).unwrap();
    assert_eq!(
        (
            confirmed.body.status,
            confirmed.body.set_at_ms,
            confirmed.versions.len()
        ),
        (Status::Confirmed, 300, 2)
    );
    assert_eq!(
        store::set_status(&mut c, p, r.id, Status::Confirmed, 400)
            .unwrap()
            .versions
            .len(),
        2,
        "no change, no version"
    );

    // Versions are capped.
    for i in 0..(MAX_VERSIONS + 5) {
        let body = Body {
            description: Some(format!("v{i}")),
            ..revenue()
        };
        store::edit(&mut c, p, r.id, &body, 500 + i as i64).unwrap();
    }
    assert_eq!(
        store::get(&c, p, r.id).unwrap().versions.len(),
        MAX_VERSIONS
    );

    // Delete and Undo.
    let gone = store::delete(&mut c, p, r.id).unwrap();
    assert!(matches!(
        store::get(&c, p, r.id),
        Err(store::StoreError::NotFound)
    ));
    store::restore(&mut c, p, &gone, 900).unwrap();
    assert_eq!(store::get(&c, p, r.id).unwrap(), gone);

    // Another project's definitions aren't touched or seen.
    assert_eq!(store::list(&c, other).unwrap().len(), 1);
    assert!(matches!(
        store::get(&c, other, r.id),
        Err(store::StoreError::NotFound)
    ));
    assert_eq!(store::delete_project(&c, p).unwrap(), 1);
    assert_eq!(store::list(&c, other).unwrap().len(), 1);
}

#[test]
fn a_failed_import_changes_nothing() {
    let mut c = db();
    let p = Id::new();
    store::add(&mut c, p, &customer(), 1).unwrap();
    let doc = yaml::write(
        "Sales",
        &[
            Definition {
                id: Id::new(),
                body: revenue(),
                versions: vec![],
            },
            Definition {
                id: Id::new(),
                body: Body {
                    name: "Customer".into(),
                    ..join()
                },
                versions: vec![],
            },
        ],
    );
    let defs = yaml::import(&doc, "shared.yaml", 2).unwrap();
    // "Customer" is already the project's: the whole import is refused.
    assert!(matches!(
        store::import(&mut c, p, &defs, 2),
        Err(store::StoreError::Duplicate(_))
    ));
    let left = store::list(&c, p).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].body.name, "Customer");
}

/// #628 review: a file's contents can never confirm a definition. Whatever an imported file
/// claims (confirmed, set by the person, from a correction, a history), it lands as a draft
/// from that file, with a new id and no versions.
#[test]
fn an_imported_file_cant_confirm_anything() {
    let mut claimed = Definition {
        id: Id::new(),
        body: revenue(),
        versions: vec![],
    };
    assert_eq!(claimed.body.status, Status::Confirmed);
    assert!(matches!(claimed.body.source, Source::Correction { .. }));
    claimed.versions.push(customer());
    let doc = yaml::write("Elsewhere", std::slice::from_ref(&claimed));
    let defs = yaml::import(&doc, "from-a-colleague.yaml", 5_000).unwrap();
    assert_eq!(defs.len(), 1);
    let d = &defs[0];
    assert_eq!(d.body.status, Status::Draft);
    assert_eq!(
        d.body.source,
        Source::Imported {
            file: "from-a-colleague.yaml".into(),
            at_ms: 5_000
        }
    );
    assert_eq!(d.body.set_at_ms, 5_000);
    assert!(d.versions.is_empty());
    assert_ne!(d.id, claimed.id);
    // What it means is kept.
    assert_eq!(d.body.words(), claimed.body.words());

    let mut c = db();
    let p = Id::new();
    store::import(&mut c, p, &defs, 5_000).unwrap();
    let stored = store::list(&c, p).unwrap();
    assert_eq!(stored[0].body.status, Status::Draft);
    assert!(matches!(stored[0].body.source, Source::Imported { .. }));

    // The store refuses an import that isn't all drafts, whoever builds it.
    for bad in [
        Definition {
            id: Id::new(),
            body: Body {
                name: "A".into(),
                ..d.body.clone()
            }
            .with_status(Status::Confirmed),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: Body {
                name: "B".into(),
                source: Source::Added,
                ..d.body.clone()
            },
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: Body {
                name: "C".into(),
                ..d.body.clone()
            },
            versions: vec![customer()],
        },
    ] {
        assert!(store::import(&mut c, p, &[bad], 6_000).is_err());
    }
    assert_eq!(store::list(&c, p).unwrap().len(), 1);
}

#[test]
fn the_yaml_round_trips_and_has_the_ossie_shape() {
    let mut r = Definition {
        id: Id::new(),
        body: revenue(),
        versions: vec![],
    };
    r.versions.push(Body {
        target: Target::Metric {
            file: "orders.csv".into(),
            query: MetricQuery {
                op: Op::Sum,
                measure: Some("amount".into()),
                filters: vec![],
            },
        },
        ..revenue()
    });
    let term = Body {
        name: "Active customer".into(),
        target: Target::Term { column: None },
        description: Some("Ordered in the last three months.".into()),
        status: Status::Draft,
        ..customer()
    };
    let defs = vec![
        r,
        Definition {
            id: Id::new(),
            body: customer(),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: join(),
            versions: vec![],
        },
        Definition {
            id: Id::new(),
            body: term,
            versions: vec![],
        },
    ];
    let text = yaml::write("Sales", &defs);
    for key in [
        "format: almend-definitions/1",
        "datasets:",
        "fields:",
        "metrics:",
        "relationships:",
        "from_columns:",
        "ai_context:",
        "synonyms:",
        "aggregate:",
        "terms:",
        "set_at: 2025-",
    ] {
        assert!(text.contains(key), "{key} in\n{text}");
    }
    let mut back = yaml::parse(&text).unwrap();
    let mut want = defs.clone();
    back.sort_by_key(|d| d.id);
    want.sort_by_key(|d| d.id);
    assert_eq!(back, want);
    // Imported, the same meanings arrive as drafts.
    let imported = yaml::import(&text, "sales.yaml", 9).unwrap();
    assert_eq!(imported.len(), want.len());
    assert!(imported.iter().all(|d| d.body.status == Status::Draft));
    let mut words: Vec<String> = imported.iter().map(|d| d.body.words()).collect();
    let mut want_words: Vec<String> = want.iter().map(|d| d.body.words()).collect();
    words.sort();
    want_words.sort();
    assert_eq!(words, want_words);
}

#[test]
fn a_bad_document_is_refused_whole() {
    let good = yaml::write(
        "Sales",
        &[Definition {
            id: Id::new(),
            body: customer(),
            versions: vec![],
        }],
    );
    assert!(yaml::parse(&good).is_ok());
    let unknown = good.replacen("format:", "sql: SELECT 1\nformat:", 1);
    assert!(
        yaml::parse(&unknown)
            .unwrap_err()
            .0
            .contains("can't be read")
    );
    let wrong = good.replace("almend-definitions/1", "almend-definitions/9");
    assert!(yaml::parse(&wrong).unwrap_err().0.contains("format"));
    let big = format!("{good}\n# {}", "x".repeat(yaml::MAX_BYTES));
    assert!(yaml::parse(&big).unwrap_err().0.contains("larger than"));
    let bad_column = good.replace("customer_name", "\"\"");
    assert!(yaml::parse(&bad_column).is_err());
    let two = yaml::write(
        "Sales",
        &[
            Definition {
                id: Id::new(),
                body: customer(),
                versions: vec![],
            },
            Definition {
                id: Id::new(),
                body: Body {
                    name: "CUSTOMER".into(),
                    target: Target::Term { column: None },
                    ..customer()
                },
                versions: vec![],
            },
        ],
    );
    assert!(
        yaml::parse(&two)
            .unwrap_err()
            .0
            .contains("Two definitions are called")
    );
}

#[test]
fn anchors_aliases_and_tags_are_refused_but_the_characters_in_text_are_fine() {
    let good = yaml::write(
        "Sales",
        &[Definition {
            id: Id::new(),
            body: Body {
                description: Some("salt, & pepper; *not* an alias, a & b".into()),
                synonyms: vec!["*star".into(), "&amp".into()],
                ..customer()
            },
            versions: vec![],
        }],
    );
    let back = yaml::parse(&good).unwrap();
    assert_eq!(
        back[0].body.description.as_deref(),
        Some("salt, & pepper; *not* an alias, a & b")
    );
    assert_eq!(back[0].body.synonyms, ["*star", "&amp"]);

    // A small alias, and a bomb: both refused before anything is built.
    let small = good
        .replacen("term: Customer", "term: &who Customer", 1)
        .replacen("set_by: person", "set_by: *who", 1);
    assert!(
        yaml::parse(&small)
            .unwrap_err()
            .0
            .contains("anchors or aliases"),
        "{small}"
    );
    let mut bomb = String::from("format: almend-definitions/1\nterms:\n- &a\n  id: x\n");
    bomb.push_str("x0: &b0 [\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"]\n");
    for i in 1..20 {
        bomb.push_str(&format!(
            "x{i}: &b{i} [*b{p}, *b{p}, *b{p}, *b{p}]\n",
            p = i - 1
        ));
    }
    let started = std::time::Instant::now();
    assert!(
        yaml::parse(&bomb)
            .unwrap_err()
            .0
            .contains("anchors or aliases")
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(2));
    let tagged = good.replacen("set_by: person", "set_by: !person person", 1);
    assert!(yaml::parse(&tagged).is_err());
}

impl Body {
    fn with_status(self, status: Status) -> Body {
        Body { status, ..self }
    }
}
