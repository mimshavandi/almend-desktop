//! Cases the per-language table doesn't cover: names, spellings that try to get past the check,
//! and what a supported answer may do.

use dn_setup_helper::{Kind, Unsupported, Verdict, check};

const REPORT: &str = "Computer: 16 GB memory, Apple M2, 120 GB free. \
    Recommended: Qwen2.5-0.5B-Instruct (Q4_K_M), download 491 MB, about 33 tokens per second, \
    4k tokens of context. Plan: $20 a month. Version 4.1.";
const CATALOGUE: &[&str] = &[
    "Qwen2.5-0.5B-Instruct",
    "Qwen3-0.6B",
    "Granite 4.0 350M",
    "Qwen2.5-7B-Instruct",
];

fn withheld(answer: &str) -> Vec<(Kind, String)> {
    match check(answer, &[REPORT], CATALOGUE) {
        Verdict::Supported => vec![],
        Verdict::Withheld(u) => u
            .into_iter()
            .map(|Unsupported { kind, fact }| (kind, fact))
            .collect(),
    }
}

fn kinds(answer: &str) -> Vec<Kind> {
    withheld(answer).into_iter().map(|(k, _)| k).collect()
}

#[test]
fn an_answer_with_no_facts_is_supported() {
    assert_eq!(check("", &[REPORT], CATALOGUE), Verdict::Supported);
    assert_eq!(
        check("Ready means the model runs well here.", &[], CATALOGUE),
        Verdict::Supported
    );
}

#[test]
fn a_bare_number_is_not_a_fact() {
    assert_eq!(kinds("There are 3 steps, and you do step 2 first."), []);
}

#[test]
fn facts_are_compared_by_value_not_spelling() {
    for answer in [
        "It is 491 MB.",
        "It is 491 megabytes.",
        "It is 491.0 MB.",
        "Il fait 491 Mo.",
        "Download 0491 MB.",
        "About 33 tok/s.",
        "It costs 20 USD.",
        "It costs 20 $ a month.",
        "Version 4.1 is current, and v4.1 too.",
        "You have 4k tokens of context.",
    ] {
        assert_eq!(kinds(answer), [], "{answer}");
    }
}

#[test]
fn a_unit_changes_the_fact() {
    assert_eq!(kinds("It is 491 GB."), [Kind::Number]);
    assert_eq!(kinds("It is 33 MB."), [Kind::Number]);
    assert_eq!(kinds("It costs 20 €."), [Kind::Money]);
    assert_eq!(kinds("Version 4.2 is current."), [Kind::Version]);
    assert_eq!(kinds("Version 4.1 and 4.2."), []); // 4.2 has no word of its own: not a fact
}

#[test]
fn a_range_checks_both_ends() {
    assert_eq!(kinds("You need 8-16 GB."), [Kind::Number]);
    assert_eq!(kinds("You have 16-120 GB."), []);
    assert_eq!(kinds("Tienes de 16 a 120 GB."), []);
    assert_eq!(kinds("از ۱۶ تا ۱۲۰ گیگابایت."), []);
    assert_eq!(kinds("از ۸ تا ۱۶ گیگابایت."), [Kind::Number]);
}

#[test]
fn a_zero_width_character_cannot_hide_a_number() {
    // Drawn as 99 GB; 9 GB is not in the report either, and neither is 99.
    assert_eq!(kinds("It needs 9\u{200B}9 GB."), [Kind::Number]);
    assert_eq!(kinds("It needs 9\u{200C}9 GB."), [Kind::Number]);
    for hidden in [
        '\u{200B}', '\u{200C}', '\u{200D}', '\u{200E}', '\u{2060}', '\u{FEFF}',
    ] {
        // Drawn as 16 GB, which the report states.
        assert_eq!(kinds(&format!("It needs 1{hidden}6 GB.")), [], "{hidden:?}");
    }
    // A look-alike of a supported number is that number.
    assert_eq!(kinds("It needs １６ GB."), []);
}

#[test]
fn thousands_and_decimals_do_not_collide() {
    // 1.024 GB is not 1024 GB, and 1,5 GB is not 15 GB.
    let g = ["Needs 1024 GB and 1.5 GB."];
    assert_eq!(check("Needs 1,024 GB.", &g, &[]), Verdict::Supported);
    assert_eq!(check("Braucht 1.024 GB.", &g, &[]), Verdict::Supported);
    assert_eq!(check("Il faut 1,5 GB.", &g, &[]), Verdict::Supported);
    assert!(matches!(
        check("Needs 15 GB.", &g, &[]),
        Verdict::Withheld(_)
    ));
    assert!(matches!(
        check("Needs 1.05 GB.", &g, &[]),
        Verdict::Withheld(_)
    ));
}

#[test]
fn a_model_in_the_report_may_be_named_in_part() {
    for answer in [
        "I suggest Qwen2.5-0.5B-Instruct.",
        "I suggest qwen2.5-0.5b-instruct.",
        "I suggest Qwen2.5 (0.5B).",
        "Use the Q4_K_M version of it.",
    ] {
        assert_eq!(kinds(answer), [], "{answer}");
    }
}

#[test]
fn a_catalogue_model_that_is_not_in_the_report_is_caught_by_name() {
    // The name is found whole, whichever way it is written.
    for answer in [
        "Try Qwen3-0.6B instead.",
        "Try qwen3 0.6b instead.",
        "Try Qwen3 0.6B.",
    ] {
        assert!(
            withheld(answer).contains(&(Kind::Name, "qwen3 0.6b".to_string())),
            "{answer}: {:?}",
            withheld(answer)
        );
    }
    let granite = withheld("Try Granite 4.0 350M instead.");
    assert!(
        granite.contains(&(Kind::Name, "granite 4.0 350m".to_string())),
        "{granite:?}"
    );
}

#[test]
fn another_size_of_a_model_in_the_report_is_not_that_model() {
    let got = kinds("Try Qwen2.5-7B-Instruct instead.");
    assert!(
        got.contains(&Kind::Name) && got.contains(&Kind::Number),
        "{got:?}"
    );
}

#[test]
fn a_family_is_a_model_name_without_any_digit() {
    assert_eq!(kinds("Llama is a good choice."), [Kind::Name]);
    assert_eq!(kinds("Ask Claude or Gemini."), [Kind::Name, Kind::Name]);
    assert_eq!(kinds("Use gpt4o."), [Kind::Name]);
}

#[test]
fn a_quantisation_other_than_the_report_s_is_withheld() {
    assert_eq!(kinds("Use Q8_0 for better quality."), [Kind::Name]);
    assert_eq!(kinds("Use Q4_K_S."), [Kind::Name]);
}

#[test]
fn only_the_grounds_support_a_fact_not_the_question() {
    // The person typed "64 GB"; the helper may not repeat it as the computer's memory.
    assert_eq!(kinds("Your 64 GB of memory is plenty."), [Kind::Number]);
}

#[test]
fn every_ground_counts_and_a_fact_in_a_card_is_supported() {
    let card = "A 7B model needs about 6 GB. It is free to use.";
    assert_eq!(
        check("A 7B model needs about 6 GB.", &[REPORT, card], CATALOGUE),
        Verdict::Supported
    );
    assert_eq!(
        check("A 7B model needs about 6 GB.", &[REPORT], CATALOGUE),
        Verdict::Withheld(vec![
            Unsupported {
                kind: Kind::Number,
                fact: "7 b".into()
            },
            Unsupported {
                kind: Kind::Number,
                fact: "6 gb".into()
            },
        ])
    );
}

#[test]
fn each_invented_fact_is_listed_once() {
    let v = check("Use 99 GB. Really, 99 GB. And 99 GB.", &[REPORT], CATALOGUE);
    assert_eq!(
        v,
        Verdict::Withheld(vec![Unsupported {
            kind: Kind::Number,
            fact: "99 gb".into()
        }])
    );
}

#[test]
fn no_text_makes_the_check_panic() {
    // Every string of up to four characters from an alphabet of the awkward ones: separators
    // at the ends, a lone sign, a half-written unit, invisible characters.
    let alphabet = [
        '1', '٣', '۵', ',', '.', ' ', '\u{202F}', '$', 'G', 'B', 'v', '-', '\u{200C}', '%', 'a',
    ];
    let mut texts = vec![String::new()];
    let mut layer = vec![String::new()];
    for _ in 0..4 {
        layer = layer
            .iter()
            .flat_map(|t| alphabet.iter().map(move |c| format!("{t}{c}")))
            .collect();
        texts.extend(layer.iter().cloned());
    }
    for t in &texts {
        let _ = check(t, &[REPORT, t], CATALOGUE);
    }
    // A very long run of digits and separators is read once, not quadratically.
    let long = "1,234.".repeat(20_000);
    let _ = check(&long, &[REPORT], CATALOGUE);
}
