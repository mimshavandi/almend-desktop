//! What SQLCipher does to Almend's main database (ADR-0038, step 3): the behaviours the
//! encryption work relies on (checked on every run, on a small database) and a measurement
//! on a database of realistic size (`#[ignore]`, run by hand).
//!
//! ```text
//! cargo test -p demios-desktop --release --lib db_measure -- --ignored --nocapture
//! ALMEND_MEASURE_SCALE=0.2 cargo test ...   # a fifth of the size
//! ```
//!
//! The database is built with the app's own migrations (`migration_sets()`) and filled with
//! generated text: conversations and messages, memory items with their full-text index, and
//! knowledge chunks with theirs. The same data is copied into an encrypted file with
//! `sqlcipher_export`, which is also what the one-time migration would do, and the same work
//! runs on both files, warm (the operating system's cache is not dropped).
//!
//! A run on an Apple-silicon Mac (release build, SQLCipher 4.20.0, 4 KiB pages, a raw key, WAL),
//! 2000 chats, 60,000 messages, 3,000 memory items, 40,000 knowledge chunks (171 MiB), milliseconds:
//!
//! | What | Plain | Encrypted |
//! |---|---:|---:|
//! | open and first read | 1.9 | 1.4 |
//! | 1,000 messages by id | 4.1 | 13.4 |
//! | read every message once | 44 | 180 |
//! | 20 memory searches (FTS5) | 3.9 | 4.2 |
//! | 20 knowledge searches (FTS5) | 82 | 94 |
//! | 1,000 single-row writes | 89 | 67 |
//! | 100 writes of 100 rows | 333 | 463 |
//! | integrity check | 324 | 720 |
//! | file size (MiB) | 170.8 | 171.7 |
//!
//! Encrypting the whole database once with `sqlcipher_export` took 1.0 s (850 MiB: 2.6 s). At
//! five times the size every ratio stayed the same. The slowest ratio is a full read of every
//! page (about 4x, 1.3 GB/s); the work a person waits for (opening, listing chats, a chat's
//! messages, searching) is within a few milliseconds of plain.

#![cfg(test)]

use std::path::Path;
use std::time::Instant;

use rusqlite::{Connection, OpenFlags, params};

use crate::state::migration_sets;

/// A raw 256-bit key, as the real one would be: hex digits only, so it can't break out of
/// the literal (as in `dn-addons`).
const KEY_HEX: &str = "2f0a9c41d7e3b85a60f1c2d49e7b3a5586d0f4c1a2b39e87654c0d1e2f3a4b5c";

fn key_pragma() -> String {
    format!("PRAGMA key = \"x'{KEY_HEX}'\";")
}

/// The pragmas `dn_store::open_connection` sets, so both files are used the same way.
fn pragmas(c: &Connection) {
    c.pragma_update(None, "foreign_keys", true).unwrap();
    c.pragma_update(None, "journal_mode", "WAL").unwrap();
    c.pragma_update(None, "secure_delete", true).unwrap();
    c.busy_timeout(std::time::Duration::from_secs(5)).unwrap();
}

fn open_plain(path: &Path) -> Connection {
    let c = Connection::open(path).unwrap();
    pragmas(&c);
    c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })
    .unwrap();
    c
}

fn open_encrypted(path: &Path) -> rusqlite::Result<Connection> {
    let c = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
    )?;
    c.execute_batch(&key_pragma())?;
    // The first read is where a wrong key shows.
    c.query_row("SELECT count(*) FROM sqlite_master", [], |r| {
        r.get::<_, i64>(0)
    })?;
    pragmas(&c);
    Ok(c)
}

/// Copies everything in `from` (plain) into a new encrypted file at `to`.
fn export_encrypted(from: &Connection, to: &Path) -> rusqlite::Result<()> {
    from.execute_batch(&format!(
        "ATTACH DATABASE '{}' AS encrypted KEY \"x'{KEY_HEX}'\";",
        to.display().to_string().replace('\'', "''")
    ))?;
    from.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
    from.execute_batch("DETACH DATABASE encrypted;")
}

/// A folder under the system's temporary folder, removed when dropped.
struct Scratch(std::path::PathBuf);
impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("almend-measure-{}", dn_core::Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ---- generated text

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// 2,000 pseudo-words, so some are common and most are not (a product of two draws leans to
/// the low end, as words do).
fn vocabulary() -> Vec<String> {
    const SYL: [&str; 24] = [
        "ka", "lo", "mi", "ner", "tu", "va", "re", "so", "an", "del", "pi", "or", "qua", "ex",
        "ti", "um", "bra", "fo", "gen", "hal", "in", "jo", "ste", "wy",
    ];
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    (0..2000)
        .map(|_| {
            (0..1 + r.below(3))
                .map(|_| SYL[r.below(SYL.len())])
                .collect::<String>()
        })
        .collect()
}

fn text(r: &mut Rng, vocab: &[String], words: usize) -> String {
    let mut out = String::with_capacity(words * 7);
    for i in 0..words {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&vocab[r.below(vocab.len()) * r.below(vocab.len()) / vocab.len()]);
    }
    out
}

struct Sizes {
    conversations: usize,
    messages_each: usize,
    memories: usize,
    chunks: usize,
}

fn sizes(scale: f64) -> Sizes {
    let n = |x: f64| ((x * scale).round() as usize).max(1);
    Sizes {
        conversations: n(2_000.0),
        messages_each: 30,
        memories: n(3_000.0),
        chunks: n(40_000.0),
    }
}

/// Builds the plain database with the app's migrations and fills it.
fn build(path: &Path, s: &Sizes) -> Connection {
    let mut c = dn_store::open(path, &migration_sets()).unwrap();
    let vocab = vocabulary();
    let mut r = Rng(42);
    let tx = c.transaction().unwrap();
    {
        let mut conv = tx
            .prepare(
                "INSERT INTO store_conversations (id, title, model, created_at, updated_at) \
                 VALUES (?1, ?2, 'local:qwen', ?3, ?3)",
            )
            .unwrap();
        let mut msg = tx
            .prepare(
                "INSERT INTO store_messages (id, conversation_id, role, content, status, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, 'complete', ?5, ?5)",
            )
            .unwrap();
        for i in 0..s.conversations {
            let id = format!("c{i:06}");
            let at = 1_700_000_000_000_i64 + i as i64 * 60_000;
            conv.execute(params![id, text(&mut r, &vocab, 5), at])
                .unwrap();
            for m in 0..s.messages_each {
                let user = m % 2 == 0;
                // Questions are short, answers long (about 1.5 KB on average).
                let words = if user { 25 } else { 400 };
                msg.execute(params![
                    format!("m{i:06}-{m:03}"),
                    id,
                    if user { "user" } else { "assistant" },
                    text(&mut r, &vocab, words),
                    at + m as i64,
                ])
                .unwrap();
            }
        }
        let mut mem = tx
            .prepare(
                "INSERT INTO memory_items (id, scope, kind, subject, text, status, trust, third_party, \
                 created_by, valid_from, created_at, updated_at) \
                 VALUES (?1, 'user', 'fact', ?2, ?3, 'active', 2, 0, 'test', 0, 0, 0)",
            )
            .unwrap();
        let mut mem_fts = tx
            .prepare("INSERT INTO memory_fts (item_id, subject, text) VALUES (?1, ?2, ?3)")
            .unwrap();
        for i in 0..s.memories {
            let (id, subject, body) = (
                format!("i{i:06}"),
                text(&mut r, &vocab, 3),
                text(&mut r, &vocab, 30),
            );
            mem.execute(params![id, subject, body]).unwrap();
            mem_fts.execute(params![id, subject, body]).unwrap();
        }
        // The trigger fills knowledge_fts.
        let mut chunk = tx
            .prepare(
                "INSERT INTO knowledge_chunks (source_id, file_id, start_line, end_line, text) \
                 VALUES ('s1', ?1, 1, 20, ?2)",
            )
            .unwrap();
        for i in 0..s.chunks {
            chunk
                .execute(params![format!("f{}", i / 40), text(&mut r, &vocab, 130)])
                .unwrap();
        }
    }
    tx.commit().unwrap();
    c
}

// ---- measuring

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

/// Milliseconds for `f`, the median of `times` runs.
fn time(times: usize, mut f: impl FnMut()) -> f64 {
    median(
        (0..times)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect(),
    )
}

fn mib(path: &Path) -> f64 {
    std::fs::metadata(path).unwrap().len() as f64 / (1024.0 * 1024.0)
}

/// Terms to search for: words that occur, from the common to the rare end.
fn terms(vocab: &[String]) -> Vec<String> {
    (0..20).map(|i| vocab[i * 17].clone()).collect()
}

struct Row {
    name: &'static str,
    plain: f64,
    enc: f64,
}

fn measure(
    c: &Connection,
    path: &Path,
    open: &dyn Fn() -> Connection,
    s: &Sizes,
) -> (Vec<(&'static str, f64)>, Vec<usize>) {
    let vocab = vocabulary();
    let terms = terms(&vocab);
    let mut out = Vec::new();
    out.push(("open and first read (ms)", time(7, || drop(open()))));
    out.push((
        "list the 50 newest chats (ms)",
        time(15, || {
            let mut q = c
                .prepare(
                    "SELECT id, title FROM store_conversations ORDER BY updated_at DESC LIMIT 50",
                )
                .unwrap();
            assert_eq!(
                q.query_map([], |r| r.get::<_, String>(0)).unwrap().count(),
                50.min(s.conversations)
            );
        }),
    ));
    out.push((
        "load one chat's messages (ms)",
        time(15, || {
            let mut q = c
                .prepare("SELECT content FROM store_messages WHERE conversation_id = 'c000100' ORDER BY created_at, id")
                .unwrap();
            q.query_map([], |r| r.get::<_, String>(0)).unwrap().count();
        }),
    ));
    out.push((
        "1,000 messages by id (ms)",
        time(5, || {
            let mut q = c
                .prepare("SELECT content FROM store_messages WHERE id = ?1")
                .unwrap();
            for i in 0..1000 {
                let id = format!(
                    "m{:06}-{:03}",
                    (i * 7) % s.conversations,
                    (i * 3) % s.messages_each
                );
                let _: Option<String> = q.query_row([id], |r| r.get(0)).ok();
            }
        }),
    ));
    out.push((
        "read every message once (ms)",
        time(3, || {
            let n: i64 = c
                .query_row("SELECT sum(length(content)) FROM store_messages", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert!(n > 0);
        }),
    ));
    let mut hits = Vec::new();
    out.push((
        "20 memory searches (ms)",
        time(5, || {
            let mut q = c
                .prepare("SELECT item_id FROM memory_fts WHERE memory_fts MATCH ?1 ORDER BY rank LIMIT 10")
                .unwrap();
            for t in &terms {
                q.query_map([t], |r| r.get::<_, String>(0)).unwrap().count();
            }
        }),
    ));
    out.push((
        "20 knowledge searches (ms)",
        time(5, || {
            let mut q = c
                .prepare(
                    "SELECT rowid FROM knowledge_fts WHERE knowledge_fts MATCH ?1 ORDER BY bm25(knowledge_fts) LIMIT 10",
                )
                .unwrap();
            for t in &terms {
                q.query_map([t], |r| r.get::<_, i64>(0)).unwrap().count();
            }
        }),
    ));
    // The answers, not the times, must match between the two files.
    for t in &terms {
        for table in ["memory_fts", "knowledge_fts"] {
            let n: i64 = c
                .query_row(
                    &format!("SELECT count(*) FROM {table} WHERE {table} MATCH ?1"),
                    [t],
                    |r| r.get(0),
                )
                .unwrap();
            hits.push(n as usize);
        }
    }
    out.push((
        "1,000 single-row writes (ms)",
        time(3, || {
            for i in 0..1000 {
                c.execute(
                    "UPDATE store_messages SET updated_at = updated_at + 1 WHERE id = ?1",
                    [format!(
                        "m{:06}-{:03}",
                        i % s.conversations,
                        i % s.messages_each
                    )],
                )
                .unwrap();
            }
        }),
    ));
    out.push((
        "100 writes of 100 rows (ms)",
        time(3, || {
            for b in 0..100 {
                c.execute_batch("BEGIN IMMEDIATE").unwrap();
                let mut q = c
                    .prepare_cached(
                        "UPDATE store_messages SET updated_at = updated_at + 1 WHERE id = ?1",
                    )
                    .unwrap();
                for i in 0..100 {
                    q.execute([format!(
                        "m{:06}-{:03}",
                        (b * 100 + i) % s.conversations,
                        i % s.messages_each
                    )])
                    .unwrap();
                }
                c.execute_batch("COMMIT").unwrap();
            }
        }),
    ));
    out.push((
        "integrity check (ms)",
        time(1, || {
            let r: String = c
                .query_row("PRAGMA integrity_check", [], |r| r.get(0))
                .unwrap();
            assert_eq!(r, "ok");
        }),
    ));
    c.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    out.push(("file size (MiB)", mib(path)));
    (out, hits)
}

/// The behaviours the encryption work relies on, on a small database, on every run.
#[test]
fn sqlcipher_does_what_the_encryption_work_relies_on() {
    let dir = Scratch::new();
    let (plain, enc) = (dir.0.join("plain.db"), dir.0.join("enc.db"));
    let s = Sizes {
        conversations: 5,
        messages_each: 4,
        memories: 20,
        chunks: 50,
    };
    let source = build(&plain, &s);
    export_encrypted(&source, &enc).unwrap();

    // The encrypted file is not a SQLite file to anyone without the key.
    let header = std::fs::read(&enc).unwrap();
    assert_ne!(&header[..16], b"SQLite format 3\0");
    assert!(
        !String::from_utf8_lossy(&header).contains("store_messages"),
        "a table name is readable in the encrypted file"
    );
    // Without the key, or with another, the file is refused at the first read.
    let keyless = Connection::open(&enc).unwrap();
    assert!(
        keyless
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r
                .get::<_, i64>(0))
            .is_err()
    );
    let other = Connection::open(&enc).unwrap();
    other
        .execute_batch(
            "PRAGMA key = \"x'00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff'\";",
        )
        .unwrap();
    assert!(
        other
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r
                .get::<_, i64>(0))
            .is_err()
    );
    // A plain file opened as if it were encrypted is refused too, not read as empty.
    let wrongly = Connection::open(&plain).unwrap();
    wrongly.execute_batch(&key_pragma()).unwrap();
    assert!(
        wrongly
            .query_row("SELECT count(*) FROM sqlite_master", [], |r| r
                .get::<_, i64>(0))
            .is_err()
    );

    // With the key it is the same data, full-text indexes included (FTS5 works).
    let e = open_encrypted(&enc).unwrap();
    let p = open_plain(&plain);
    for sql in [
        "SELECT count(*) FROM store_messages",
        "SELECT count(*) FROM memory_fts",
        "SELECT count(*) FROM knowledge_chunks",
        "SELECT count(*) FROM knowledge_fts",
    ] {
        let a: i64 = p.query_row(sql, [], |r| r.get(0)).unwrap();
        let b: i64 = e.query_row(sql, [], |r| r.get(0)).unwrap();
        assert_eq!(a, b, "{sql}");
        assert!(a > 0, "{sql}");
    }
    // Searches find the same rows with the same text. The terms are words taken from the
    // plain copy's own rows, so each one must match something there: two empty answers
    // can't pass for "the same".
    for (table, source) in [
        (
            "memory_fts",
            "SELECT text FROM memory_fts ORDER BY rowid LIMIT 10",
        ),
        (
            "knowledge_fts",
            "SELECT text FROM knowledge_chunks ORDER BY id LIMIT 10",
        ),
    ] {
        let mut words: Vec<String> = p
            .prepare(source)
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .flat_map(|t| {
                t.unwrap()
                    .split(' ')
                    .take(2)
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .collect();
        words.sort();
        words.dedup();
        assert!(words.len() >= 10, "{table}: too few terms to mean anything");
        let sql = format!(
            "SELECT rowid, text FROM {table} WHERE {table} MATCH ?1 ORDER BY rowid LIMIT 5"
        );
        let hits = |c: &Connection, t: &str| -> Vec<(i64, String)> {
            c.prepare(&sql)
                .unwrap()
                .query_map([t], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        for t in &words {
            let (a, b) = (hits(&p, t), hits(&e, t));
            assert!(
                !a.is_empty(),
                "{table}: {t:?} found nothing in the plain copy"
            );
            assert_eq!(a, b, "{table}: {t:?}");
        }
    }
    // Message text, not only counts, is the same.
    let sample = "SELECT id, content FROM store_messages ORDER BY id LIMIT 20";
    let text_of = |c: &Connection| -> Vec<(String, String)> {
        c.prepare(sample)
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let (a, b) = (text_of(&p), text_of(&e));
    assert_eq!(a.len(), 20);
    assert_eq!(a, b);
    let r: String = e
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(r, "ok");
    // It is the SQLCipher the build says it is, and it writes in WAL mode.
    let version: String = e
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .unwrap();
    assert!(!version.is_empty());
    let mode: String = e
        .query_row("PRAGMA journal_mode", [], |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    // The write-ahead log is encrypted as well. A plain database's log shows the same sentence
    // (the control: the check can see plain text when there is some), the encrypted one's
    // doesn't, and neither log is empty.
    let sentence = "a-distinct-sentence-for-the-log";
    let write = "UPDATE store_messages SET content = 'a-distinct-sentence-for-the-log' WHERE id = 'm000000-000'";
    p.execute(write, []).unwrap();
    e.execute(write, []).unwrap();
    let log = |path: &Path| std::fs::read(format!("{}-wal", path.display())).unwrap();
    let (plain_log, enc_log) = (log(&plain), log(&enc));
    assert!(
        !plain_log.is_empty() && !enc_log.is_empty(),
        "a log is empty"
    );
    assert!(
        String::from_utf8_lossy(&plain_log).contains(sentence),
        "the control failed: the plain log doesn't show the sentence"
    );
    assert!(
        !String::from_utf8_lossy(&enc_log).contains(sentence),
        "plain text in the write-ahead log"
    );
}

#[test]
#[ignore = "a measurement, run by hand (see the module docs)"]
fn measure_sqlcipher_on_a_database_of_realistic_size() {
    let scale: f64 = std::env::var("ALMEND_MEASURE_SCALE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    let s = sizes(scale);
    let dir = Scratch::new();
    let (plain, enc) = (dir.0.join("plain.db"), dir.0.join("enc.db"));

    let t = Instant::now();
    let source = build(&plain, &s);
    source
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .unwrap();
    println!(
        "built the plain database in {:.1} s",
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    export_encrypted(&source, &enc).unwrap();
    let export_s = t.elapsed().as_secs_f64();
    drop(source);

    let pc = open_plain(&plain);
    let ec = open_encrypted(&enc).unwrap();
    let (p, p_hits) = measure(&pc, &plain, &|| open_plain(&plain), &s);
    let (e, e_hits) = measure(&ec, &enc, &|| open_encrypted(&enc).unwrap(), &s);
    assert_eq!(
        p_hits, e_hits,
        "a search found different things in the encrypted file"
    );

    let version: String = ec
        .query_row("PRAGMA cipher_version", [], |r| r.get(0))
        .unwrap();
    let page: String = ec
        .query_row("PRAGMA cipher_page_size", [], |r| r.get(0))
        .unwrap();
    let rows: Vec<Row> = p
        .iter()
        .zip(&e)
        .map(|((name, plain), (_, enc))| Row {
            name,
            plain: *plain,
            enc: *enc,
        })
        .collect();

    println!("\nSQLCipher {version}, page size {page}, raw key (no key stretching), warm cache");
    println!(
        "{} chats, {} messages, {} memory items, {} knowledge chunks (scale {scale})",
        s.conversations,
        s.conversations * s.messages_each,
        s.memories,
        s.chunks
    );
    println!("encrypting the whole database with sqlcipher_export: {export_s:.1} s\n");
    println!("| What | Plain | Encrypted | Encrypted / plain |");
    println!("|---|---:|---:|---:|");
    for r in rows {
        println!(
            "| {} | {:.2} | {:.2} | {:.2}x |",
            r.name,
            r.plain,
            r.enc,
            r.enc / r.plain
        );
    }
}
