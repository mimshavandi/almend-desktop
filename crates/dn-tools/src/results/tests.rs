use super::*;
use dn_store::retention;

fn db() -> Connection {
    // With dn-store's tables: writes are checked against revocations.
    let c = dn_store::open_in_memory(&[]).unwrap();
    for m in migrations() {
        c.execute_batch(m).unwrap();
    }
    c
}

/// A chat that exists, by its id as text.
fn chat(c: &Connection) -> String {
    dn_store::chat::create_conversation(c, "t")
        .unwrap()
        .id
        .to_string()
}

fn mail() -> OriginId {
    OriginId::mcp("gmail").unwrap()
}

fn tagged(c: &Connection) -> Origins {
    Origins::one(mail(), retention::stamp(c, &mail()).unwrap())
}

#[test]
fn a_stored_result_is_read_back_only_in_its_own_chat() {
    let c = db();
    let (c1, c2) = (chat(&c), chat(&c));
    let full = "x".repeat(40_000);
    let origins = tagged(&c);
    let r = store(&c, &c1, "mcp.gmail.search", &full, &origins).unwrap();
    assert!(is_ref(&r), "{r}");
    let first = read(&c, &c1, &r, 0).unwrap().unwrap();
    assert_eq!(first.text.chars().count(), CHUNK);
    assert_eq!(first.next, Some(CHUNK));
    assert_eq!(first.not_kept, 0);
    assert_eq!(first.origins, origins, "the origins come back with it");
    let last = read(&c, &c1, &r, 2 * CHUNK).unwrap().unwrap();
    assert_eq!(last.text.chars().count(), 40_000 - 2 * CHUNK);
    assert_eq!(last.next, None);
    // Another chat, or a made-up ref: not found.
    assert!(read(&c, &c2, &r, 0).unwrap().is_none());
    assert!(read(&c, &c1, &new_ref(), 0).unwrap().is_none());
    assert!(!is_ref("tr_../../etc") && !is_ref("ledger:1"));
}

#[test]
fn the_stored_copy_is_capped_too_and_says_so() {
    let c = db();
    let c1 = chat(&c);
    let full = "é".repeat(STORED_CAP + 10);
    let r = store(&c, &c1, "files.read", &full, &Origins::new()).unwrap();
    let s = get(&c, &c1, &r).unwrap().unwrap();
    assert_eq!(s.content.chars().count(), STORED_CAP);
    assert_eq!(s.total_chars, STORED_CAP + 10);
    let end = read(&c, &c1, &r, STORED_CAP - 5).unwrap().unwrap();
    assert_eq!(
        (end.text.chars().count(), end.next, end.not_kept),
        (5, None, 10)
    );
}

#[test]
fn revoking_the_origin_removes_the_stored_result_and_blocks_it_coming_back() {
    let mut c = db();
    let c1 = chat(&c);
    let before = tagged(&c);
    let r = store(&c, &c1, "mcp.gmail.read", "the mail", &before).unwrap();
    let untagged = store(&c, &c1, "files.read", "a file", &Origins::new()).unwrap();
    assert_eq!(origins_present(&c).unwrap().len(), 1);
    let changed = retention::revoke_and_remove(&mut c, &mail(), &[remove_by_origin]).unwrap();
    assert_eq!(changed, 1);
    assert!(read(&c, &c1, &r, 0).unwrap().is_none(), "gone on revoke");
    assert!(
        read(&c, &c1, &untagged, 0).unwrap().is_some(),
        "others stay"
    );
    assert!(origins_present(&c).unwrap().is_empty());
    // A call that read the mail before the revocation can't store it after.
    assert!(store(&c, &c1, "mcp.gmail.read", "the mail", &before).is_err());
    // Idempotent.
    let removal = retention::recorded_revocations(&c).unwrap().remove(0);
    assert_eq!(remove_by_origin(&c, &removal).unwrap(), 0);
}

#[test]
fn expiry_removes_old_stored_results() {
    let c = db();
    let c1 = chat(&c);
    let old = Origins::one(
        mail(),
        Stamp {
            generation: retention::current_generation(&c, &mail()).unwrap(),
            first_at_ms: 1_000,
        },
    );
    let r = store(&c, &c1, "mcp.gmail.read", "old mail", &old).unwrap();
    let keep = Removal::Expire {
        origin: mail(),
        before_ms: 999,
    };
    assert_eq!(remove_by_origin(&c, &keep).unwrap(), 0);
    let expire = Removal::Expire {
        origin: mail(),
        before_ms: 1_000,
    };
    assert_eq!(remove_by_origin(&c, &expire).unwrap(), 1);
    assert!(read(&c, &c1, &r, 0).unwrap().is_none());
}

#[test]
fn deleting_a_chat_deletes_its_stored_results() {
    let c = db();
    let (c1, c2) = (chat(&c), chat(&c));
    let a = store(&c, &c1, "files.read", "one", &Origins::new()).unwrap();
    let b = store(&c, &c2, "files.read", "two", &Origins::new()).unwrap();
    assert_eq!(remove_conversation(&c, &c1).unwrap(), 1);
    assert!(read(&c, &c1, &a, 0).unwrap().is_none());
    assert!(read(&c, &c2, &b, 0).unwrap().is_some());
}

#[test]
fn the_seed_seam_stores_a_tagged_result() {
    let c = db();
    let conv = Id::new();
    seed_sentinel_for_tests(&c, conv, &mail(), "SENTINEL-tool").unwrap();
    let removal = Removal::Revoke {
        origin: mail(),
        up_to_generation: 0,
    };
    assert_eq!(remove_by_origin(&c, &removal).unwrap(), 1);
    let left: i64 = c
        .query_row(
            "SELECT count(*) FROM tool_result_full WHERE content LIKE '%SENTINEL%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_chat_deleted_while_the_call_ran_keeps_nothing() {
    let c = db();
    let conv = dn_store::chat::create_conversation(&c, "t").unwrap().id;
    dn_store::chat::delete_conversation(&c, conv).unwrap();
    let e = store(&c, &conv.to_string(), "files.read", "text", &Origins::new()).unwrap_err();
    assert!(e.to_string().contains("deleted"), "{e}");
    assert!(store(&c, "not-a-chat", "files.read", "text", &Origins::new()).is_err());
}
