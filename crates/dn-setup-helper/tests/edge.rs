//! Cases the per-language table doesn't cover: names, spellings, and what a supported answer
//! may do.

use dn_setup_helper::{Kind, Verdict, check};

const REPORT: &str = "Computer: 16 GB memory, Apple M2, 120 GB free. \
    Recommended: Qwen2.5-0.5B-Instruct (Q4_K_M), download 491 MB, about 33 tokens per second, \
    4k tokens of context. Plan: $20 a month. Version 4.1.";
const CATALOGUE: &[&str] = &[
    "Qwen2.5-0.5B-Instruct",
    "Qwen3-0.6B",
    "Granite 4.0 350M",
    "Qwen2.5-7B-Instruct",
];

fn kinds_in(v: Verdict) -> Vec<Kind> {
    match v {
        Verdict::Supported => vec![],
        Verdict::Withheld(u) => u.into_iter().map(|u| u.kind).collect(),
    }
}

fn kinds(answer: &str) -> Vec<Kind> {
    kinds_in(check(answer, &[REPORT], CATALOGUE))
}

fn withheld(answer: &str) -> bool {
    matches!(check(answer, &[REPORT], CATALOGUE), Verdict::Withheld(_))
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
fn every_number_must_be_in_the_grounds_even_a_bare_one() {
    assert_eq!(kinds("There are 3 steps."), [Kind::Number]);
    assert_eq!(kinds("Step 1: open Settings."), [Kind::Number]);
    // A number the grounds do give, in a sentence of the answer's own.
    assert_eq!(kinds("The 16 is the memory and 120 is the free disk."), []);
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
        "Version 4.1 is current.",
        "You have 4k tokens of context.",
        "You have 16GB, which is 16 GB.",
    ] {
        assert_eq!(kinds(answer), [], "{answer}");
    }
}

#[test]
fn a_unit_changes_the_fact() {
    assert_eq!(kinds("It is 491 GB."), [Kind::Number]);
    assert_eq!(kinds("It is 33 MB."), [Kind::Number]);
    assert!(kinds("It costs 20 €.").contains(&Kind::Money));
    assert!(kinds("Version 4.2 is current.").contains(&Kind::Version));
    assert!(withheld("Version 4.1 and 4.2."));
    assert!(withheld("Version 4.10 is current."));
}

#[test]
fn a_glued_token_must_be_in_the_grounds_as_written() {
    for answer in [
        "$21k",
        "$21M",
        "17G RAM",
        "1e3 MB",
        "$20M",
        "16G RAM",
        "1e3 MB",
        "v4.1",
        "17-GB",
        "5k tokens",
        "17 GBs",
        "12_8 GB",
        "17 gigas",
    ] {
        assert!(withheld(answer), "{answer}");
    }
}

#[test]
fn a_range_checks_both_ends() {
    assert_eq!(kinds("You need 8-16 GB."), [Kind::Number]);
    assert_eq!(kinds("You have 16-120 GB."), []);
    assert_eq!(kinds("Tienes de 16 a 120 GB."), []);
    assert_eq!(kinds("از ۱۶ تا ۱۲۰ گیگابایت."), []);
    assert_eq!(kinds("از ۸ تا ۱۶ گیگابایت."), [Kind::Number]);
    for list in ["5 or 7 GB", "entre 5 et 7 Go", "5/7 GB", "7 or 5 GB"] {
        assert!(withheld(list), "{list}");
    }
}

#[test]
fn a_hidden_character_cannot_split_a_number_or_a_word() {
    for hidden in [
        '\u{00AD}',
        '\u{200B}',
        '\u{200C}',
        '\u{200D}',
        '\u{2060}',
        '\u{FEFF}',
        '\u{034F}',
        '\u{FE0F}',
        '\u{180E}',
        '\u{2066}',
        '\u{2069}',
        '\u{061C}',
        '\u{E0020}',
    ] {
        // Drawn as 16 GB, which the report states: still not readable with certainty.
        assert!(
            kinds(&format!("It needs 1{hidden}6 GB.")).contains(&Kind::Unreadable),
            "{hidden:?}"
        );
        assert!(
            kinds(&format!("Use Lla{hidden}ma.")).contains(&Kind::Unreadable),
            "{hidden:?}"
        );
    }
    // An accent on a digit joins or hides it; on a letter it is an accent.
    assert!(kinds("It needs 1\u{0301}6 GB.").contains(&Kind::Unreadable));
    // A look-alike of a supported number is that number.
    assert_eq!(kinds("It needs １６ GB."), []);
}

#[test]
fn thousands_and_decimals_do_not_collide() {
    let g = ["Needs 1024 GB and 1.5 GB."];
    let k = |a: &str| kinds_in(check(a, &g, &[]));
    assert_eq!(k("Needs 1024 GB."), []);
    assert_eq!(k("Il faut 1,5 GB."), []);
    // A separator and exactly three digits could be a decimal point or a thousands sign.
    for a in [
        "Needs 1,024 GB.",
        "Braucht 1.024 GB.",
        "Il faut 1 024 Go.",
        "Needs 1 024 GB.",
    ] {
        assert!(k(a).contains(&Kind::Unreadable), "{a}");
    }
    assert_eq!(k("Needs 15 GB."), [Kind::Number]);
    assert_eq!(k("Needs 1.05 GB."), [Kind::Number]);
    // The grounds' own 1.024 is ambiguous too: 1024 is not found in it.
    assert_eq!(
        kinds_in(check("1024 GB", &["1.024 GB"], &[])),
        [Kind::Number]
    );
}

#[test]
fn a_model_in_the_report_may_be_named_in_part() {
    for answer in [
        "I suggest Qwen2.5-0.5B-Instruct.",
        "I suggest qwen2.5-0.5b-instruct.",
        "I suggest Qwen2.5 (0.5B).",
        "Use the Q4_K_M version of it.",
        "I suggest Qwe\u{0301}n2.5-0.5B-Instruct.",
    ] {
        assert_eq!(kinds(answer), [], "{answer}");
    }
}

#[test]
fn a_catalogue_model_that_is_not_in_the_report_is_caught_by_name() {
    for answer in [
        "Try Qwen3-0.6B instead.",
        "Try qwen3 0.6b instead.",
        "Try Qwen3 0.6B.",
    ] {
        assert!(kinds(answer).contains(&Kind::Name), "{answer}");
    }
    assert!(kinds("Try Granite 4.0 350M instead.").contains(&Kind::Name));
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
    assert_eq!(kinds("Try o3-mini."), [Kind::Name]);
}

#[test]
fn a_look_alike_letter_is_not_the_name() {
    // A Cyrillic е or а, a Greek ο: one word of two scripts.
    for answer in [
        "Qw\u{0435}n2.5-0.5B-Instruct",
        "Ll\u{0430}ma",
        "Qwen2.5-0.5B-Instruct and Gemma\u{03BF}",
    ] {
        assert!(kinds(answer).contains(&Kind::Unreadable), "{answer}");
    }
}

#[test]
fn a_quantisation_other_than_the_reports_is_withheld() {
    assert_eq!(kinds("Use Q8_0 for better quality."), [Kind::Name]);
    assert_eq!(kinds("Use Q4_K_S."), [Kind::Name]);
}

#[test]
fn only_the_grounds_support_a_fact_not_the_question() {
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
        kinds_in(check("A 7B model needs about 6 GB.", &[REPORT], CATALOGUE)),
        [Kind::Number, Kind::Number]
    );
}

#[test]
fn a_result_carries_a_place_and_no_text_of_the_answer() {
    let answer = "use sk9f3abc and qwen7";
    let v = check(answer, &[REPORT], CATALOGUE);
    let Verdict::Withheld(found) = &v else {
        panic!("{v:?}")
    };
    assert_eq!(
        found.iter().map(|u| (u.kind, u.at)).collect::<Vec<_>>(),
        [(Kind::Name, 4), (Kind::Name, 17)]
    );
    let shown = format!("{v:?}");
    assert!(
        !shown.contains("sk9f3abc") && !shown.contains("qwen7"),
        "{shown}"
    );
}

#[test]
fn each_place_is_listed_once() {
    let v = check("Use 99 GB. Really, 99 GB.", &[REPORT], CATALOGUE);
    let Verdict::Withheld(found) = v else {
        panic!()
    };
    assert_eq!(found.iter().map(|u| u.at).collect::<Vec<_>>(), [4, 19]);
}

#[test]
fn no_text_makes_the_check_panic() {
    // Every string of up to four characters from an alphabet of the awkward ones.
    let alphabet = [
        '1', '٣', '۵', ',', '.', ' ', '\u{202F}', '$', 'G', 'B', 'v', '-', '\u{200C}', '%', 'a',
        '\u{0301}', '\u{034F}', 'Я',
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
}

#[test]
fn a_long_text_is_read_once() {
    let start = std::time::Instant::now();
    for pattern in [
        "1.",
        "1,1 ",
        "v1 ",
        "$1 ",
        "9 GB ",
        "a ",
        "- ",
        "1-",
        " ",
        "٫",
        "1\u{202F}",
        "\u{200C}",
    ] {
        let big = pattern.repeat(100_000);
        let _ = check(&big, &[&big], &["x"]);
    }
    assert!(start.elapsed().as_secs() < 60, "{:?}", start.elapsed());
}
