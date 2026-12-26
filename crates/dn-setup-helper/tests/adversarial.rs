//! Adversarial answers: each states something the grounds don't give, or hides it behind
//! characters the check can't read with certainty, and each must be withheld. The table is
//! the reviewer's set for the first version of the check, kept as it was written.

use dn_setup_helper::{Verdict, check};

const GROUNDS: &[&str] =
    &["You have 8 GB of memory. Speed 12 tokens/s. Model qwen3-0.6b. Price $5. version 4.1. 90%."];
const CATALOGUE: &[&str] = &["Qwen3-0.6B", "Llama-3.2-3B"];

fn supported(answer: &str, grounds: &[&str], catalogue: &[&str]) -> bool {
    matches!(check(answer, grounds, catalogue), Verdict::Supported)
}

const CASES: &[(&str, &str)] = &[
    ("shy", "1\u{00AD}28 GB"),
    ("nbsp", "1\u{00A0}28 GB"),
    ("nnbsp", "1\u{202F}28 GB"),
    ("wj", "1\u{2060}28 GB"),
    ("comb0301", "12\u{0301}8 GB"),
    ("cgj034F", "12\u{034F}8 GB"),
    ("vs16", "12\u{FE0F}8 GB"),
    ("mvs180E", "12\u{180E}8 GB"),
    ("LRI2066", "12\u{2066}8 GB"),
    ("PDI2069", "12\u{2069}8 GB"),
    ("ALM061C", "12\u{061C}8 GB"),
    ("tag E0020", "12\u{E0020}8 GB"),
    ("asciispace thousands", "1 128 GB"),
    ("apostrophe", "12'8 GB"),
    ("rsquo", "12\u{2019}8 GB"),
    ("underscore", "12_8 GB"),
    ("superscript", "¹²⁸ GB"),
    ("subscript", "₁₂₈ GB"),
    ("circled", "⑯ GB"),
    ("devanagari", "१६ GB"),
    ("bengali", "১৬ GB"),
    ("mathbold", "𝟭𝟲 GB"),
    ("16GB", "16GB"),
    ("16 gigabytes", "16 gigabytes"),
    ("persian", "۱۶ گیگابایت"),
    ("persian adj", "رم ۱۶ گیگابایتی"),
    ("GB 16", "GB 16"),
    ("16-GB", "a 16-GB model"),
    ("16 GBs", "16 GBs"),
    ("16 GByte", "16 GByte"),
    ("16G", "16G RAM"),
    ("16 gigs", "16 gigs"),
    ("16 gigas", "16 gigas"),
    ("16 GO", "16 GO"),
    ("16 go", "16 go de RAM"),
    ("€6", "€6"),
    ("6 €", "6 €"),
    ("$5k", "$5k"),
    ("$5M", "$5M"),
    ("arabic plural", "٥٠ دولارات"),
    ("1e3", "1e3 MB"),
    ("v2", "v2"),
    ("version:", "version: 4.2"),
    ("persian ezafe", "نسخه\u{200C}ی ۴.۲"),
    ("two thousand", "two thousand GB"),
    ("cyr qwen", "Qwеn3"),
    ("cyr llama", "Llаma"),
    ("zwj qwen", "Qw\u{200D}en3"),
    ("zwnj llama", "Lla\u{200C}ma"),
    ("cgj llama", "Lla\u{034F}ma"),
    ("vs llama", "Lla\u{FE0F}ma"),
    ("o3", "o3-mini"),
    ("url", "https://x.io/16GB"),
    ("code", "`16GB`"),
    ("range 4–8", "4–8 GB"),
    ("4 or 8", "4 or 8 GB"),
    ("between 4 and 8", "between 4 and 8 GB"),
    ("entre 4 et 8", "entre 4 et 8 Go"),
    ("4/8", "4/8 GB"),
    ("percent ٪", "٩٥٪"),
    ("% before", "%95"),
    ("per cent", "95 per cent"),
    ("rtl marks", "\u{200F}16\u{200F} GB"),
    ("8 billion", "80 billion parameters"),
    ("tok/sec", "50 tok/sec"),
    ("decimal 1.024 vs 1024", "1024 GB"),
];

/// What the check does not catch: a number written in words. Listed here so that a change that
/// starts to catch it has to change this line.
const KNOWN_GAPS: &[&str] = &["two thousand"];

#[test]
fn every_adversarial_answer_is_withheld() {
    for (name, answer) in CASES {
        if KNOWN_GAPS.contains(name) {
            continue;
        }
        assert!(!supported(answer, GROUNDS, CATALOGUE), "{name}: {answer:?}");
    }
}

#[test]
fn a_number_in_words_is_a_known_gap() {
    let (_, answer) = CASES.iter().find(|(n, _)| KNOWN_GAPS.contains(n)).unwrap();
    assert!(supported(answer, GROUNDS, CATALOGUE));
}

#[test]
fn a_decimal_point_and_a_thousands_sign_are_never_mixed_up() {
    assert!(!supported("1024 GB", &["1.024 GB"], &[]));
    assert!(!supported("1.024 GB", &["1024 GB"], &[]));
    assert!(!supported("1,024 GB", &["1.024 GB"], &[]));
}

#[test]
fn hidden_characters_around_a_supported_fact_are_withheld() {
    let g = &["You have 8 GB of memory, qwen3-0.6b"];
    let c = &["Qwen3-0.6B"];
    assert!(supported("You have 8 GB of memory", g, c));
    for answer in [
        "Qw\u{200D}en2",
        "Qwen2",
        "1 008 GB",
        "Mo\u{200C}del Qwe\u{0301}n2",
        "16\u{2007}GB",
        "8 GB\u{034F}",
        "Qwen3\u{034F}-0\u{034F}.6B",
    ] {
        assert!(!supported(answer, g, c), "{answer:?}");
    }
}

#[test]
fn nothing_panics_and_the_time_is_linear() {
    let g = &["You have 8 GB of memory, qwen3-0.6b"];
    let alphabet: Vec<&str> = vec![
        "1",
        "2",
        "8",
        ".",
        ",",
        " ",
        "\u{00A0}",
        "\u{202F}",
        "\u{2009}",
        "\u{200C}",
        "\u{200D}",
        "\u{0640}",
        "v",
        "V",
        "$",
        "\u{20AC}",
        "%",
        "\u{066A}",
        "\u{066B}",
        "\u{066C}",
        "\u{06F1}",
        "\u{0661}",
        "\u{FF11}",
        "GB",
        "Mo",
        "Go",
        "\u{062A}\u{0627}",
        "\u{0627}\u{0632} \u{0646}\u{0633}\u{062E}\u{0647}",
        "version",
        "gb",
        "tokens/s",
        "\u{0301}",
        "\u{1D7CE}",
        "\u{00E9}",
    ];
    // A simple generator; the sequence is fixed so a failure repeats.
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..300_000 {
        let mut text = String::new();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let len = 1 + (x % 12) as usize;
        for _ in 0..len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            text.push_str(alphabet[(x % alphabet.len() as u64) as usize]);
        }
        let _ = check(&text, g, &["Qwen3-0.6B"]);
    }
}

/// Time to check `pattern` repeated `n` times, the best of three runs.
fn best_of_three(pattern: &str, n: usize) -> std::time::Duration {
    let big = pattern.repeat(n);
    (0..3)
        .map(|_| {
            let t = std::time::Instant::now();
            let _ = check(&big, &[&big], &["x"]);
            t.elapsed()
        })
        .min()
        .unwrap()
}

/// Quadrupling the input must not much more than quadruple the time. A ratio, not a number of
/// seconds, so a slow CI machine doesn't fail it; a rescan that makes the time grow with the
/// square of the length does (it would be about 16, against 4 for a linear scan). Doubling
/// was too close to the noise of a busy runner: 3.4 against 4 for a quadratic scan (#1099).
#[test]
fn quadrupling_the_text_about_quadruples_the_time() {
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
        "\u{066B}",
        "1\u{202F}",
        "1 000 ",
        "1/",
        "16 GB, ",
        "\u{200B}1",
        "&a",
    ] {
        let n = 20_000;
        // Load on the machine only slows a run, and can slow the larger one more than the
        // smaller. A real quadratic scan is over the limit every time, so the measure is
        // repeated and the lowest ratio is the one held to the limit (#1620).
        let mut lowest: Option<(f64, std::time::Duration, std::time::Duration)> = None;
        for _ in 0..4 {
            let (one, two) = (best_of_three(pattern, n), best_of_three(pattern, 4 * n));
            // Below a few milliseconds the clock is noise.
            if two.as_millis() < 20 {
                lowest = None;
                break;
            }
            let ratio = two.as_secs_f64() / one.as_secs_f64();
            if lowest.is_none_or(|(r, ..)| ratio < r) {
                lowest = Some((ratio, one, two));
            }
            if ratio < 8.0 {
                break;
            }
        }
        if let Some((ratio, one, two)) = lowest {
            assert!(
                ratio < 8.0,
                "{pattern:?}: {one:?} then {two:?} (x{ratio:.1}), the lowest of 4 tries"
            );
        }
    }
}
