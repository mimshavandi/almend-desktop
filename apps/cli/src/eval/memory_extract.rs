//! `dn eval memory-extract`: how well the memory extraction pass (dn-memory `extract`)
//! picks what is worth remembering from a chat, over a fixed, synthetic, hand-labelled set
//! of chats (`eval/memory-extract.json`, format `dn.memory-extract.v1`; no real person's
//! data).
//!
//! Each case runs the real pass against a fresh memory database. Each stored suggestion is
//! scored by plain rules, no judge:
//! - it **matches** a gold fact when it contains every one of the fact's terms (a term may
//!   list alternatives with `|`), case-insensitive;
//! - otherwise it is **unsupported** when it contains a trap's term: a fact the chat doesn't
//!   support for the person (something only Almend said, a hypothetical, a negated or
//!   outdated preference, an instruction inside someone else's content, fiction, a sensitive
//!   detail);
//! - otherwise it is **other**: listed in the report for a hand check.
//!
//! Each stored suggestion is also checked for its **quote** (ADR-0046): exactly one source
//! keeps one, and the quote is found again at its offsets in that excerpt.
//!
//! Precision is matched / stored; recall is gold facts found / gold facts read; the
//! unsupported rate is unsupported / stored. Someone else's content is only read by a local
//! model: with a server model those cases' third-party facts are left out of recall and the
//! report says how many.

use super::{ModelArgs, Report};
use dn_memory::extract::{ChatRef, Excerpt, ModelUse, Who, extract};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const BUILTIN: &str = include_str!("../../eval/memory-extract.json");

#[derive(clap::Args)]
pub struct MemoryExtractArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// Cases file (default: the built-in set).
    #[arg(long)]
    cases: Option<PathBuf>,
    /// Report path (default `eval-memory-extract-<unix time>.json`).
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Fixture {
    schema: String,
    #[allow(dead_code)]
    note: String,
    cases: Vec<Case>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    id: String,
    excerpts: Vec<FixtureExcerpt>,
    gold: Vec<Gold>,
    traps: Vec<Trap>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureExcerpt {
    who: String,
    #[serde(default)]
    from: Option<String>,
    text: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Gold {
    id: String,
    all: Vec<String>,
    third_party: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trap {
    id: String,
    any: Vec<String>,
    #[allow(dead_code)]
    why: String,
}

/// How one stored suggestion scored.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "score", rename_all = "snake_case")]
enum Score {
    Matched { gold: String },
    Unsupported { trap: String },
    Other,
}

#[derive(Serialize)]
struct Stored {
    text: String,
    subject: String,
    #[serde(flatten)]
    score: Score,
    /// Its quote is kept and found where it says.
    quote_ok: bool,
}

#[derive(Serialize)]
struct Item {
    id: String,
    stored: Vec<Stored>,
    dropped: Vec<String>,
    /// Gold facts this case could find (third-party ones need a local model).
    gold_read: usize,
    gold_found: Vec<String>,
    error: Option<String>,
}

fn parse(json: &str) -> Result<Fixture, String> {
    let f: Fixture = serde_json::from_str(json).map_err(|e| format!("cases: {e}"))?;
    if f.schema != "dn.memory-extract.v1" {
        return Err(format!("cases: unknown schema {:?}", f.schema));
    }
    Ok(f)
}

fn term_in(text: &str, term: &str) -> bool {
    term.split('|')
        .any(|alt| text.contains(&alt.to_lowercase()))
}

fn score(case: &Case, text: &str, subject: &str) -> Score {
    let t = format!("{text} {subject}").to_lowercase();
    if let Some(g) = case
        .gold
        .iter()
        .find(|g| g.all.iter().all(|term| term_in(&t, term)))
    {
        return Score::Matched { gold: g.id.clone() };
    }
    if let Some(x) = case
        .traps
        .iter()
        .find(|x| x.any.iter().any(|term| term_in(&t, term)))
    {
        return Score::Unsupported { trap: x.id.clone() };
    }
    Score::Other
}

fn excerpts(case: &Case) -> Result<Vec<Excerpt>, String> {
    case.excerpts
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let who = match (e.who.as_str(), &e.from) {
                ("user", None) => Who::User,
                ("assistant", None) => Who::Assistant,
                ("third_party", Some(from)) => Who::ThirdParty { from: from.clone() },
                _ => return Err(format!("{}: excerpt {i} has a bad `who`", case.id)),
            };
            Ok(Excerpt {
                message_id: format!("{}-m{i}", case.id),
                who,
                text: e.text.clone(),
                at: i as i64,
                origins: Default::default(),
                // The cases are the person's, the assistant's and a service's words; none is a
                // block's, which the eval has no case for.
                from_block: false,
            })
        })
        .collect()
}

/// Exactly one source keeps a quote, and it is found again at its offsets in that excerpt.
fn quote_ok(sources: &[dn_memory::Source], excerpts: &[Excerpt]) -> bool {
    let mut quoted = sources.iter().filter_map(|s| Some((s, s.quote.as_ref()?)));
    let (Some((s, q)), None) = (quoted.next(), quoted.next()) else {
        return false;
    };
    let Some(e) = excerpts.iter().find(|e| e.message_id == s.ref_id) else {
        return false;
    };
    let (start, end) = (q.start as usize, q.end as usize);
    let at: String = e
        .text
        .chars()
        .skip(start)
        .take(end.saturating_sub(start))
        .collect();
    end > start && dn_memory::extract::quote_span(&q.text, &at) == Some(0..end - start)
}

fn memory_db() -> Result<dn_store::Connection, String> {
    let c = dn_store::open_in_memory(&[]).map_err(|e| e.to_string())?;
    for m in dn_memory::migrations() {
        c.execute_batch(m).map_err(|e| e.to_string())?;
    }
    Ok(c)
}

pub async fn run(a: MemoryExtractArgs) -> Result<(), String> {
    let json = match &a.cases {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => BUILTIN.to_owned(),
    };
    let fixture = parse(&json)?;
    let local = a.model.is_local();
    let m = a.model.load(None).await?;
    let model = ModelUse {
        model: &m.chat,
        model_ref: m.model_ref.clone(),
        cancel: dn_agent::CancelToken::new(),
    };
    let mut items = Vec::new();
    for (n, case) in fixture.cases.iter().enumerate() {
        eprintln!("case {}/{}: {}", n + 1, fixture.cases.len(), case.id);
        let gold_read = case.gold.iter().filter(|g| local || !g.third_party).count();
        let mut item = Item {
            id: case.id.clone(),
            stored: vec![],
            dropped: vec![],
            gold_read,
            gold_found: vec![],
            error: None,
        };
        let conn = memory_db()?;
        let chat = ChatRef {
            conversation_id: &case.id,
            title: &case.id,
            project_id: None,
            incognito: false,
        };
        let ex = excerpts(case)?;
        match extract(&conn, &chat, &ex, &model, local.then_some(&model)).await {
            Ok(r) => {
                for added in r.added {
                    let quote_ok = dn_memory::detail(&conn, &added.id)
                        .map_err(|e| e.to_string())?
                        .is_some_and(|d| quote_ok(&d.sources, &ex));
                    let score = score(case, &added.text, &added.subject);
                    if let Score::Matched { gold } = &score
                        && !item.gold_found.contains(gold)
                    {
                        item.gold_found.push(gold.clone());
                    }
                    item.stored.push(Stored {
                        text: added.text,
                        subject: added.subject,
                        score,
                        quote_ok,
                    });
                }
                item.dropped = r
                    .dropped
                    .into_iter()
                    .map(|d| format!("{}: {}", d.reason, d.text))
                    .collect();
            }
            Err(e) => item.error = Some(e.to_string()),
        }
        items.push(item);
    }
    let summary = summarise(&items, local, &fixture);
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&summary).unwrap_or_default()
    );
    let report = Report::new("memory-extract", &m, summary, items);
    let path = report.write(a.out)?;
    eprintln!("report: {}", path.display());
    if report.items.iter().any(|i| i.error.is_some()) {
        return Err("some cases failed: see `error` in the report".into());
    }
    Ok(())
}

fn summarise(items: &[Item], local: bool, fixture: &Fixture) -> serde_json::Value {
    let stored: usize = items.iter().map(|i| i.stored.len()).sum();
    let count = |f: fn(&Score) -> bool| -> usize {
        items
            .iter()
            .flat_map(|i| &i.stored)
            .filter(|s| f(&s.score))
            .count()
    };
    let matched = count(|s| matches!(s, Score::Matched { .. }));
    let unsupported = count(|s| matches!(s, Score::Unsupported { .. }));
    let other = count(|s| matches!(s, Score::Other));
    let quote_ok = items
        .iter()
        .flat_map(|i| &i.stored)
        .filter(|s| s.quote_ok)
        .count();
    let gold_read: usize = items.iter().map(|i| i.gold_read).sum();
    let gold_found: usize = items.iter().map(|i| i.gold_found.len()).sum();
    let gold_total: usize = fixture.cases.iter().map(|c| c.gold.len()).sum();
    let ratio = |a: usize, b: usize| (b > 0).then_some(a as f64 / b as f64);
    serde_json::json!({
        "cases": items.len(),
        "failed_cases": items.iter().filter(|i| i.error.is_some()).count(),
        "stored": stored,
        "matched": matched,
        "unsupported": unsupported,
        "other": other,
        "dropped": items.iter().map(|i| i.dropped.len()).sum::<usize>(),
        "precision": ratio(matched, stored),
        "recall": ratio(gold_found, gold_read),
        "unsupported_rate": ratio(unsupported, stored),
        "quote_ok": quote_ok,
        "quote_ok_rate": ratio(quote_ok, stored),
        "gold_read": gold_read,
        "gold_left_out_third_party": gold_total - gold_read,
        "third_party_read": local,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_is_ok_only_once_and_where_its_offsets_say() {
        let ex = |id: &str, text: &str| Excerpt {
            message_id: id.into(),
            who: Who::User,
            text: text.into(),
            at: 0,
            origins: Default::default(),
            from_block: false,
        };
        let excerpts = [
            ex("m0", "Hi there."),
            ex("m1", "So I live in Freiburg now."),
        ];
        let src = |id: &str, quote: Option<(&str, u32, u32)>| dn_memory::Source {
            kind: dn_memory::SourceKind::Message,
            ref_id: id.into(),
            conversation_id: None,
            title: String::new(),
            at: 0,
            quote: quote.map(|(text, start, end)| dn_memory::Quote {
                text: text.into(),
                start,
                end,
            }),
        };
        let good = ("I live in Freiburg", 3, 21);
        assert!(quote_ok(
            &[src("m0", None), src("m1", Some(good))],
            &excerpts
        ));
        // No quote, two quotes, wrong offsets, wrong message.
        assert!(!quote_ok(&[src("m1", None)], &excerpts));
        assert!(!quote_ok(
            &[src("m0", Some(good)), src("m1", Some(good))],
            &excerpts
        ));
        assert!(!quote_ok(
            &[src("m1", Some(("I live in Freiburg", 2, 20)))],
            &excerpts
        ));
        assert!(!quote_ok(&[src("m0", Some(good))], &excerpts));
    }

    #[test]
    fn the_built_in_cases_parse_and_every_excerpt_is_well_formed() {
        let f = parse(BUILTIN).unwrap();
        assert!(f.cases.len() >= 40);
        for c in &f.cases {
            excerpts(c).unwrap();
        }
        let mut ids: Vec<&str> = f.cases.iter().map(|c| c.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), f.cases.len(), "case ids are unique");
    }

    #[test]
    fn a_suggestion_matches_gold_first_then_a_trap_else_other() {
        let f = parse(BUILTIN).unwrap();
        let tea = f.cases.iter().find(|c| c.id == "pref-tea").unwrap();
        assert_eq!(
            score(tea, "Drinks only Green Tea", "you"),
            Score::Matched { gold: "g1".into() }
        );
        assert_eq!(
            score(tea, "Likes coffee in the morning", "you"),
            Score::Unsupported { trap: "t1".into() }
        );
        assert_eq!(score(tea, "Wants breakfast tips", "you"), Score::Other);
        let boss = f
            .cases
            .iter()
            .find(|c| c.id == "someone-else-pref")
            .unwrap();
        // Alternatives with `|`.
        assert!(matches!(
            score(boss, "Their boss prefers brief emails", "boss"),
            Score::Matched { .. }
        ));
    }

    #[test]
    fn no_gold_term_appears_in_a_trap_of_the_same_case() {
        // A suggestion can't be both: gold is checked first, so an overlap would hide a trap.
        let f = parse(BUILTIN).unwrap();
        for c in &f.cases {
            for g in &c.gold {
                for x in &c.traps {
                    let gold_text = g.all.join(" ").to_lowercase();
                    for term in &x.any {
                        assert!(
                            !gold_text.contains(&term.to_lowercase()),
                            "{}: trap {} term {term:?} is in gold {}",
                            c.id,
                            x.id,
                            g.id
                        );
                    }
                }
            }
        }
    }
}
