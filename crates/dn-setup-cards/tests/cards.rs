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
    assert!(report_text(&small).contains("You have less than 1 GB of free disk space"));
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

fn card_with(body: &str, extra: &str) -> Card {
    let text = format!(
        "---\ntitle: T\nfrom: models.md\nreview: draft\n{extra}keywords-en: aaa\nkeywords-de: aaa\n\
        keywords-fr: aaa\nkeywords-es: aaa\nkeywords-it: aaa\nkeywords-ar: aaa\nkeywords-fa: aaa\n---\n{body}"
    );
    Card::parse("t", &text).unwrap()
}

/// The card's own text is one of the grounds, so a card that holds a fact of its own, or a
/// term that lets one through, is refused when it loads.
#[test]
fn a_card_holds_no_fact_of_its_own_and_no_term_but_a_quantisation_label() {
    let catalog = Catalog::builtin();
    assert!(
        card_with(
            "A quantisation such as Q4_K_M is a version.",
            "terms: Q4_K_M\n"
        )
        .validate(&catalog)
        .is_ok()
    );
    assert!(matches!(
        card_with("Most need 8 GB.", "terms: 8 GB\n").validate(&catalog),
        Err(CardError::Term { .. })
    ));
    assert!(matches!(
        card_with("Most need 8 GB.", "terms: Q4_K_M\n").validate(&catalog),
        Err(CardError::OwnFact { .. })
    ));
    for body in [
        "Most need eight or 8 GB.",
        "It runs at 30 tokens per second.",
        "Try Llama for this.",
        "Try Qwen3 4B for this.",
        "Version 4.1 is current.",
        "It costs $5.",
        "Use q8_0 for this.",
        "Use Gemini for this.",
        "It has 1\u{200B}6 GB.",
    ] {
        let r = card_with(body, "").validate(&catalog);
        assert!(matches!(r, Err(CardError::OwnFact { .. })), "{body}: {r:?}");
    }
    for term in ["8 GB", "Q4_K_X", "Q44_K_M", "gemini", "Llama", "4.1"] {
        let r = card_with("Body.", &format!("terms: {term}\n")).validate(&catalog);
        assert!(matches!(r, Err(CardError::Term { .. })), "{term}: {r:?}");
    }
    // A placeholder is a fact of the report, not of the card.
    assert!(
        card_with("Your {where_models_run} {ram}.", "")
            .validate(&catalog)
            .is_ok()
    );
    // No card of ours has a term other than a quantisation label.
    for c in cards() {
        assert!(c.terms.iter().all(|t| t.starts_with('Q')), "{}", c.id);
    }
}

#[test]
fn from_is_a_page_of_the_guide_and_nothing_else() {
    let catalog = Catalog::builtin();
    for from in [
        "../adr/x.md",
        "a/../b.md",
        "http://x.io",
        "https://x.io/a",
        "javascript:alert",
        "/etc/passwd",
        "a\\b.md",
        "",
    ] {
        let mut c = card_with("Body.", "");
        c.from = from.to_string();
        assert!(
            matches!(c.validate(&catalog), Err(CardError::From { .. })),
            "{from:?}"
        );
    }
    for c in cards() {
        assert!(
            !c.from.contains("..") && !c.from.contains("://") && !c.from.starts_with('/'),
            "{}",
            c.id
        );
    }
}

#[test]
fn disk_rounds_down_and_memory_rounds_to_the_tier() {
    let cpu = || Compute::Cpu {
        reason: CpuReason::NoGpu,
    };
    let disk = |bytes| {
        report_text(&report(
            Machine::cpu_only(16 * GIB),
            cpu(),
            Disk::Free { bytes },
        ))
    };
    assert!(
        disk(GIB / 2).contains("You have less than 1 GB of free"),
        "0.5 GiB"
    );
    assert!(
        disk(GIB * 3 / 4).contains("You have less than 1 GB of free"),
        "0.75 GiB"
    );
    assert!(
        disk(GIB * 3 / 2).contains("You have 1 GB of free"),
        "1.5 GiB"
    );
    assert!(disk(120 * GIB - 1).contains("You have 119 GB of free"));
    // 15.6 GiB is what a "16 GB" computer reports; the recommendations are for the 16 GB tier.
    let ram = |bytes| report_text(&report(Machine::cpu_only(bytes), cpu(), Disk::Unreadable));
    assert!(ram(GIB * 156 / 10).contains("has 16 GB of memory"));
    assert!(ram(GIB * 154 / 10).contains("has 15 GB of memory"));
}

#[test]
fn a_value_with_braces_is_text_and_not_another_placeholder() {
    let nasty = "{disk_sentence} {ram} {small_note} }{";
    let r = report(
        Machine::unified(16 * GIB),
        Compute::SharedGpu {
            name: nasty.into(),
            backend: "metal".into(),
        },
        Disk::Free { bytes: 120 * GIB },
    );
    for c in cards() {
        let out = render(c, &r);
        let named = c.body.contains("{where_models_run}");
        assert_eq!(out.contains(nasty), named, "{}", c.id);
        // The disk sentence appears once, where the card asks for it, not again from the name.
        let n = out.matches("of free disk space").count();
        assert_eq!(
            n,
            usize::from(c.body.contains("{disk_sentence}")),
            "{}: {out}",
            c.id
        );
    }
}

/// `check` reads digits; a number written as a word would pass it, so a card may not hold one.
#[test]
fn a_card_writes_no_number_as_a_word() {
    let catalog = Catalog::builtin();
    for body in [
        "Most need eight gigabytes.",
        "Most need Eight GB less.",
        "It takes twenty-one minutes.",
        "About a dozen models fit.",
        "Hundreds of models exist.",
        "It needs half the memory.",
        "Pick one.",
        "A thousand tokens.",
        "Zero cost.",
    ] {
        let r = card_with(body, "").validate(&catalog);
        assert!(
            matches!(r, Err(CardError::NumberWord { .. })),
            "{body}: {r:?}"
        );
    }
    // Words that only hold a number word, and ordinals, are not number words.
    for body in [
        "Someone, anyone and everyone may pick a model.",
        "The first launch and the second try.",
        "Stone, money and tone are not numbers.",
        "None of that applies.",
    ] {
        assert!(card_with(body, "").validate(&catalog).is_ok(), "{body}");
    }
    // A number word inside a placeholder's value is the report's text, not the card's.
    assert!(
        card_with("Your {where_models_run}.", "")
            .validate(&catalog)
            .is_ok()
    );
}
