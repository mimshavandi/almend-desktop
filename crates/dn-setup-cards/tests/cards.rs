//! The cards: what the files hold, that no card states a fact the report doesn't, and that
//! every card, for every kind of computer, passes the post-check against its grounds.

use dn_models::catalog::Catalog;
use dn_models::compute::{Compute, CpuReason};
use dn_models::fit::{GIB, Machine};
use dn_models::setup::{Disk, SetupReport};
use dn_setup_cards::{Card, CardError, FILES, Lang, Review, cards, grounds, render, report_text};
use dn_setup_helper::{Verdict, check};
use std::path::Path;

fn catalogue_names() -> Vec<String> {
    Catalog::builtin()
        .models
        .iter()
        .map(|m| m.name.clone())
        .collect()
}

fn report(machine: Machine, compute: Compute, disk: Disk) -> SetupReport {
    SetupReport::build(
        &machine,
        compute,
        disk,
        "linux",
        "x86_64",
        &Catalog::builtin(),
    )
}

/// Computers that differ in what the cards print: memory, where models run, the disk reading,
/// and a computer too small for any local model.
fn reports() -> Vec<(&'static str, SetupReport)> {
    let cpu = || Compute::Cpu {
        reason: CpuReason::NoGpu,
    };
    vec![
        (
            "shared graphics, 16 GB",
            report(
                Machine::unified(16 * GIB),
                Compute::SharedGpu {
                    name: "Apple M2".into(),
                    backend: "metal".into(),
                },
                Disk::Free { bytes: 120 * GIB },
            ),
        ),
        (
            "graphics card, 64 GB, 1 TB free",
            report(
                Machine::discrete(64 * GIB, 24 * GIB),
                Compute::Gpu {
                    name: "NVIDIA GeForce RTX 4090".into(),
                    backend: "cuda".into(),
                    vram: 24 * GIB,
                },
                Disk::Free { bytes: 1024 * GIB },
            ),
        ),
        (
            "processor, 8 GB",
            report(
                Machine::cpu_only(8 * GIB),
                cpu(),
                Disk::Free { bytes: 40 * GIB },
            ),
        ),
        (
            "disk unreadable",
            report(Machine::cpu_only(16 * GIB), cpu(), Disk::Unreadable),
        ),
        (
            "too small",
            report(
                Machine::cpu_only(GIB / 2),
                cpu(),
                Disk::Free { bytes: GIB / 4 },
            ),
        ),
    ]
}

fn supported(v: &Verdict) -> bool {
    matches!(v, Verdict::Supported)
}

#[test]
fn the_listed_files_are_the_files_in_the_folder() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user/setup");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    on_disk.sort();
    let mut listed: Vec<String> = FILES.iter().map(|(id, _)| format!("{id}.md")).collect();
    listed.sort();
    assert_eq!(on_disk, listed);
}

#[test]
fn every_card_is_complete_and_still_a_draft() {
    assert!(cards().len() >= 8);
    for c in cards() {
        assert!(!c.title.is_empty() && !c.body.is_empty(), "{}", c.id);
        // The owner's review (#1033) turns this to `Reviewed`, card by card.
        assert_eq!(c.review, Review::Draft, "{}", c.id);
        for lang in Lang::ALL {
            assert!(
                c.keywords(lang).len() >= 4,
                "{} has too few keywords in {}",
                c.id,
                lang.code()
            );
        }
    }
}

#[test]
fn a_card_names_only_models_in_the_catalogue() {
    let catalog = Catalog::builtin();
    for c in cards() {
        c.validate(&catalog).unwrap();
        // A model's name in the body is a fact the report doesn't give.
        for m in &catalog.models {
            assert!(
                !c.body.to_lowercase().contains(&m.name.to_lowercase()),
                "{} names {}",
                c.id,
                m.name
            );
        }
    }
    let ghost = "---\ntitle: T\nfrom: models.md\nreview: draft\nmodels: no-such-model\n\
        keywords-en: aaa\nkeywords-de: aaa\nkeywords-fr: aaa\nkeywords-es: aaa\nkeywords-it: aaa\n\
        keywords-ar: aaa\nkeywords-fa: aaa\n---\nBody.\n";
    let card = Card::parse("ghost", ghost).unwrap();
    assert_eq!(
        card.validate(&catalog),
        Err(CardError::UnknownModel {
            id: "ghost".into(),
            model: "no-such-model".into()
        })
    );
}

/// GitHub's heading anchors: lowercase, spaces to hyphens, punctuation dropped.
fn slug(heading: &str) -> String {
    heading
        .trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '-')
        .map(|c| if c == ' ' { '-' } else { c })
        .collect()
}

#[test]
fn every_card_links_to_a_page_and_heading_that_exist() {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/user");
    for c in cards() {
        let (page, anchor) = c
            .from
            .split_once('#')
            .map_or((c.from.as_str(), None), |(p, a)| (p, Some(a)));
        let text = std::fs::read_to_string(guide.join(page))
            .unwrap_or_else(|_| panic!("{}: {page}", c.id));
        if let Some(a) = anchor {
            let found = text
                .lines()
                .filter_map(|l| l.trim_start_matches('#').strip_prefix(' '))
                .any(|h| slug(h) == a);
            assert!(found, "{}: no heading #{a} in {page}", c.id);
        }
    }
}

#[test]
fn a_card_that_is_malformed_is_refused() {
    let ok = "---\ntitle: T\nfrom: models.md\nreview: draft\nkeywords-en: aaa\nkeywords-de: aaa\n\
        keywords-fr: aaa\nkeywords-es: aaa\nkeywords-it: aaa\nkeywords-ar: aaa\nkeywords-fa: aaa\n---\n";
    assert!(Card::parse("x", &format!("{ok}Body {{ram}}.")).is_ok());
    assert!(matches!(
        Card::parse("x", &format!("{ok}Body {{nope}}.")),
        Err(CardError::Placeholder { .. })
    ));
    assert!(matches!(
        Card::parse("x", &format!("{ok}Body {{small_note}} more.")),
        Err(CardError::SmallNote { .. })
    ));
    assert!(matches!(
        Card::parse("x", &format!("{ok}One.\nTwo.")),
        Err(CardError::Body { .. })
    ));
    assert!(matches!(
        Card::parse("x", "no header"),
        Err(CardError::Header { .. })
    ));
    let with_body = format!("{ok}Body.");
    assert!(matches!(
        Card::parse("x", &with_body.replace("draft", "done")),
        Err(CardError::Review { .. })
    ));
    assert!(matches!(
        Card::parse("x", &with_body.replace("keywords-fa", "keywords-xx")),
        Err(CardError::Key { .. })
    ));
    assert!(matches!(
        Card::parse("x", &with_body.replace("from: models.md\n", "")),
        Err(CardError::Missing { .. })
    ));
    assert!(matches!(Card::parse("x", ok), Err(CardError::Body { .. })));
}

#[test]
fn a_rendered_card_has_no_placeholder_left_and_no_empty_gap() {
    for (name, r) in reports() {
        for c in cards() {
            let out = render(c, &r);
            assert!(!out.contains('{') && !out.contains('}'), "{name}: {}", c.id);
            assert!(!out.contains("  ") && out == out.trim(), "{name}: {}", c.id);
        }
    }
}

/// The strict test: the only grounds are the report and the words a card declares. A card
/// that says a number, a model or a version that this computer's report doesn't give fails.
#[test]
fn every_card_states_only_what_the_report_gives() {
    let names = catalogue_names();
    let catalogue: Vec<&str> = names.iter().map(String::as_str).collect();
    for (name, r) in reports() {
        for c in cards() {
            let terms = c.terms.join(" ");
            let g = [report_text(&r), terms];
            let grounds: Vec<&str> = g.iter().map(String::as_str).collect();
            let out = render(c, &r);
            let v = check(&out, &grounds, &catalogue);
            assert!(supported(&v), "{name}: {}: {out:?} {v:?}", c.id);
        }
    }
}

/// ADR-0029 §2: what the model is given is the report and the picked cards, and the post-check
/// reads against exactly that. Every card, picked alone and together with the others, passes.
#[test]
fn every_card_passes_the_post_check_against_its_grounds() {
    let names = catalogue_names();
    let catalogue: Vec<&str> = names.iter().map(String::as_str).collect();
    for (name, r) in reports() {
        let all: Vec<&Card> = cards().iter().collect();
        let mut picks: Vec<Vec<&Card>> = cards().iter().map(|c| vec![c]).collect();
        picks.push(all);
        for picked in picks {
            let g = grounds(&r, &picked);
            let grounds: Vec<&str> = g.iter().map(String::as_str).collect();
            for c in &picked {
                let out = render(c, &r);
                let v = check(&out, &grounds, &catalogue);
                assert!(supported(&v), "{name}: {}: {out:?} {v:?}", c.id);
            }
        }
    }
}

#[test]
fn the_check_has_teeth_against_a_card_that_states_a_fact_the_report_lacks() {
    let names = catalogue_names();
    let catalogue: Vec<&str> = names.iter().map(String::as_str).collect();
    let (_, r) = reports().remove(0);
    for body in [
        "You have 99 GB of memory.",
        "Use Qwen3 4B for this.",
        "That costs $5 a month.",
        "It runs at 40 tokens per second.",
    ] {
        let text = format!(
            "---\ntitle: T\nfrom: models.md\nreview: draft\nkeywords-en: aaa\nkeywords-de: aaa\n\
            keywords-fr: aaa\nkeywords-es: aaa\nkeywords-it: aaa\nkeywords-ar: aaa\nkeywords-fa: aaa\n---\n{body}"
        );
        let card = Card::parse("bad", &text).unwrap();
        let out = render(&card, &r);
        let report = report_text(&r);
        assert!(!supported(&check(&out, &[&report], &catalogue)), "{body}");
    }
}

#[test]
fn the_report_is_written_the_way_the_check_reads_it() {
    let (_, big) = reports().remove(1);
    let t = report_text(&big);
    assert!(
        t.contains("64 GB of memory") && t.contains("1024 GB of free disk"),
        "{t}"
    );
    assert!(!t.contains(','), "no thousands separator or decimals: {t}");
    let (_, small) = reports().remove(4);
    assert!(
        report_text(&small).contains("less than 1 GB of free disk")
            || report_text(&small).contains("less than 1 GB")
    );
    let (_, unread) = reports().remove(3);
    assert!(report_text(&unread).contains("We couldn't check your free disk space."));
}

#[test]
fn the_grounds_are_the_report_then_the_picked_cards_as_rendered() {
    let (_, r) = reports().remove(0);
    let picked: Vec<&Card> = cards().iter().take(2).collect();
    let g = grounds(&r, &picked);
    assert_eq!(g.len(), 3);
    assert_eq!(g[0], report_text(&r));
    assert_eq!(g[1], render(picked[0], &r));
    assert_eq!(g[2], render(picked[1], &r));
}
