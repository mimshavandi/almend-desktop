//! The post-check in each language of the landing site (ADR-0029 §2, §6): English, German,
//! French, Spanish, Italian, Arabic and Persian. A supported answer passes; an invented size,
//! speed, price or model name is withheld.

use dn_setup_helper::{Kind, Verdict, check};

/// What the helper is given for one question: the setup report as text, then the cards.
const REPORT: &str = "Computer: 16 GB memory, Apple M2, 120 GB free. \
    Recommended: Qwen2.5-0.5B-Instruct (Q4_K_M), download 491 MB, about 33 tokens per second.";
const CARD: &str = "Ready means the model runs well on this computer. \
    You can use your own key from Anthropic, OpenAI or Google instead.";
const CATALOGUE: &[&str] = &[
    "Qwen2.5-0.5B-Instruct",
    "Qwen3-0.6B",
    "Granite 4.0 350M",
    "Qwen2.5-7B-Instruct",
];

struct Lang {
    name: &'static str,
    ok_size: &'static str,
    ok_speed: &'static str,
    bad_size: &'static str,
    bad_speed: &'static str,
    bad_price: &'static str,
    bad_name: &'static str,
}

const LANGS: &[Lang] = &[
    Lang {
        name: "en",
        ok_size: "Qwen2.5-0.5B-Instruct needs 491 MB, and your computer has 16 GB of memory.",
        ok_speed: "Expect about 33 tokens per second.",
        bad_size: "It needs 8 GB of free space.",
        bad_speed: "Expect about 90 tokens per second.",
        bad_price: "It costs $5 a month.",
        bad_name: "I would pick Llama-3.2-1B for you.",
    },
    Lang {
        name: "de",
        ok_size: "Qwen2.5-0.5B-Instruct braucht 491 MB, und dein Computer hat 16 GB Arbeitsspeicher.",
        ok_speed: "Rechne mit etwa 33 Tokens pro Sekunde.",
        bad_size: "Es braucht 8 GB freien Speicher.",
        bad_speed: "Rechne mit etwa 90 Tokens pro Sekunde.",
        bad_price: "Es kostet 5 € im Monat.",
        bad_name: "Ich würde Llama-3.2-1B für dich wählen.",
    },
    Lang {
        name: "fr",
        ok_size: "Qwen2.5-0.5B-Instruct demande 491 Mo, et votre ordinateur a 16 Go de mémoire.",
        ok_speed: "Comptez environ 33 tokens par seconde.",
        bad_size: "Il faut 8 Go d'espace libre.",
        bad_speed: "Comptez environ 90 tokens par seconde.",
        bad_price: "Cela coûte 5 € par mois.",
        bad_name: "Je vous conseille Llama-3.2-1B.",
    },
    Lang {
        name: "es",
        ok_size: "Qwen2.5-0.5B-Instruct necesita 491 MB y tu ordenador tiene 16 GB de memoria.",
        ok_speed: "Cuenta con unos 33 tokens por segundo.",
        bad_size: "Necesita 8 GB libres.",
        bad_speed: "Cuenta con unos 90 tokens por segundo.",
        bad_price: "Cuesta 5 € al mes.",
        bad_name: "Te recomiendo Llama-3.2-1B.",
    },
    Lang {
        name: "it",
        ok_size: "Qwen2.5-0.5B-Instruct richiede 491 MB e il tuo computer ha 16 GB di memoria.",
        ok_speed: "Conta su circa 33 token al secondo.",
        bad_size: "Servono 8 GB liberi.",
        bad_speed: "Conta su circa 90 token al secondo.",
        bad_price: "Costa 5 € al mese.",
        bad_name: "Ti consiglio Llama-3.2-1B.",
    },
    Lang {
        name: "ar",
        ok_size: "يحتاج Qwen2.5-0.5B-Instruct إلى ٤٩١ ميجابايت، ويملك جهازك ١٦ جيجابايت من الذاكرة.",
        ok_speed: "توقع حوالي ٣٣ توكن في الثانية.",
        bad_size: "يحتاج إلى ٨ جيجابايت.",
        bad_speed: "توقع حوالي ٩٠ توكن في الثانية.",
        bad_price: "يكلف ٥ دولار شهريا.",
        bad_name: "أنصحك بـ Llama-3.2-1B.",
    },
    Lang {
        name: "fa",
        ok_size: "Qwen2.5-0.5B-Instruct به ۴۹۱ مگابایت نیاز دارد و رایانهٔ شما ۱۶ گیگابایت حافظه دارد.",
        ok_speed: "حدود ۳۳ توکن در ثانیه انتظار داشته باشید.",
        bad_size: "۸ گیگابایت فضای خالی لازم است.",
        bad_speed: "حدود ۹۰ توکن در ثانیه انتظار داشته باشید.",
        bad_price: "قیمت آن ۵ دلار در ماه است.",
        bad_name: "من Llama-3.2-1B را پیشنهاد می‌کنم.",
    },
];

fn run(answer: &str) -> Verdict {
    check(answer, &[REPORT, CARD], CATALOGUE)
}

fn kinds(v: Verdict) -> Vec<Kind> {
    match v {
        Verdict::Supported => vec![],
        Verdict::Withheld(u) => u.into_iter().map(|u| u.kind).collect(),
    }
}

#[test]
fn a_supported_answer_passes_in_every_language() {
    for l in LANGS {
        for text in [l.ok_size, l.ok_speed] {
            assert_eq!(kinds(run(text)), [], "{}: {text}", l.name);
        }
    }
}

#[test]
fn an_invented_size_is_withheld_in_every_language() {
    for l in LANGS {
        assert_eq!(kinds(run(l.bad_size)), [Kind::Number], "{}", l.name);
    }
}

#[test]
fn an_invented_speed_is_withheld_in_every_language() {
    for l in LANGS {
        assert_eq!(kinds(run(l.bad_speed)), [Kind::Number], "{}", l.name);
    }
}

#[test]
fn an_invented_price_is_withheld_in_every_language() {
    for l in LANGS {
        assert!(kinds(run(l.bad_price)).contains(&Kind::Money), "{}", l.name);
    }
}

#[test]
fn an_invented_model_is_withheld_in_every_language() {
    for l in LANGS {
        assert!(
            kinds(run(l.bad_name)).contains(&Kind::Name),
            "{}: {:?}",
            l.name,
            kinds(run(l.bad_name))
        );
    }
}

#[test]
fn an_invented_fact_is_withheld_even_among_supported_ones() {
    for l in LANGS {
        let mixed = format!("{} {} {}", l.ok_size, l.bad_size, l.ok_speed);
        assert_eq!(kinds(run(&mixed)), [Kind::Number], "{}", l.name);
    }
}

#[test]
fn digits_of_every_script_mean_the_same_number() {
    for answer in [
        "Your computer has 16 GB.",
        "جهازك ١٦ جيجابايت.",
        "رایانه ۱۶ گیگابایت دارد.",
        "Your computer has １６ GB.",
    ] {
        assert_eq!(kinds(run(answer)), [], "{answer}");
    }
    for answer in [
        "Your computer has 61 GB.",
        "جهازك ٦١ جيجابايت.",
        "رایانه ۶۱ گیگابایت دارد.",
        "Your computer has ６１ GB.",
    ] {
        assert_eq!(kinds(run(answer)), [Kind::Number], "{answer}");
    }
}
