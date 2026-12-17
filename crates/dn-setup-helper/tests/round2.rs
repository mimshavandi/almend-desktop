//! Second review: a slash between digits, character references, quote marks of the seven
//! languages, a decimal comma in a glued token, signs and leading zeros. The natural answers
//! are the reviewer's set of 70 (ten per language); none may be withheld.

use dn_setup_helper::{Verdict, check};

const R: &str = "Computer: 16 GB memory, Apple M2, 120 GB free. Recommended: Qwen2.5-0.5B-Instruct (Q4_K_M), download 491 MB, about 33 tokens per second.";
const C: &str = "Ready means the model runs well on this computer. You can use your own key from Anthropic, OpenAI or Google instead.";
const CAT: &[&str] = &[
    "Qwen2.5-0.5B-Instruct",
    "Qwen3-0.6B",
    "Granite 4.0 350M",
    "Qwen2.5-7B-Instruct",
];

fn ok(answer: &str) -> bool {
    matches!(check(answer, &[R, C], CAT), Verdict::Supported)
}

#[test]
fn a_slash_between_digits_is_a_decimal_point_in_persian() {
    for answer in [
        "۱۲۰/۱۶ گیگابایت",
        "۱۶/۰ گیگابایت",
        "120/16 GB",
        "16/120 GB",
        "16/ 120 GB",
    ] {
        // "16/ 120" has no slash between digits: both numbers are in the grounds.
        if answer == "16/ 120 GB" {
            assert!(ok(answer), "{answer}");
        } else {
            assert!(!ok(answer), "{answer}");
        }
    }
    // The exact text in the grounds is fine.
    let g = ["Resolution 16/9, 16 GB."];
    assert!(matches!(check("It is 16/9.", &g, &[]), Verdict::Supported));
    assert!(matches!(check("اندازه ۱۶/۹", &g, &[]), Verdict::Supported));
    assert!(!matches!(
        check("It is 16/90.", &g, &[]),
        Verdict::Supported
    ));
    assert!(!matches!(
        check("It is 116/9.", &g, &[]),
        Verdict::Supported
    ));
}

#[test]
fn a_character_reference_is_refused() {
    for answer in [
        "It needs 16&half; GB.",
        "It needs 16&period;5 GB",
        "16&#8203;0 GB",
        "16&#x2F;0 GB",
        "16 &amp; 120 GB",
        "It needs 16\u{FF06}half; GB.",
    ] {
        assert!(!ok(answer), "{answer}");
    }
    // A plain ampersand is ordinary.
    assert!(ok("Apple M2 & 16 GB"));
    assert!(ok("AT&T 16 GB; fine"));
}

#[test]
fn markup_between_digits_is_refused() {
    for answer in ["It needs 1<i>2</i>0 GB.", "It needs 1<b></b>20 GB."] {
        assert!(!ok(answer), "{answer}");
    }
}

#[test]
fn quote_marks_of_the_seven_languages_are_ordinary() {
    for answer in [
        "\u{201E}Bereit\u{2018} hei\u{00DF}t 16 GB.",
        "\u{201A}Bereit\u{2018} 16 GB",
        "\u{201E}Bereit\u{201C} 16 GB",
        "\u{00AB} Pr\u{00EA}t \u{00BB} 16 Go",
        "\u{2039}Pr\u{00EA}t\u{203A} 16 Go",
        "\u{201C}Ready\u{201D} 16 GB",
        "\u{2018}Ready\u{2019} 16 GB",
        "It\u{2019}s 16 GB.",
    ] {
        assert!(ok(answer), "{answer}");
    }
}

#[test]
fn a_decimal_comma_in_a_glued_token_is_a_dot() {
    for answer in [
        "Das 0,5B-Modell l\u{00E4}uft.",
        "Le mod\u{00E8}le 0,5B tourne.",
        "The 0.5B model runs.",
        "The 0.50B model runs.",
    ] {
        assert!(ok(answer), "{answer}");
    }
    for answer in ["Das 0,6B-Modell.", "Das 1,024B-Modell.", "Das 05B-Modell."] {
        assert!(!ok(answer), "{answer}");
    }
}

#[test]
fn a_sign_in_front_of_a_number_is_not_in_the_grounds() {
    for answer in [
        "It needs -16 GB.",
        "+16 GB more",
        "It needs \u{2212}16 GB.",
        "(-16 GB)",
    ] {
        assert!(!ok(answer), "{answer}");
    }
    // Ranges and names are not signs.
    assert!(ok("You have 16-120 GB."));
    assert!(ok("Qwen2.5-0.5B-Instruct runs."));
    // A sign the grounds give is fine.
    assert!(matches!(
        check("It is -16 degrees.", &["Now -16 degrees."], &[]),
        Verdict::Supported
    ));
}

#[test]
fn a_leading_zero_is_refused() {
    for answer in [
        "It needs 016 GB.",
        "It needs 0016 GB.",
        "It needs 016GB.",
        "Download 0491 MB.",
    ] {
        assert!(!ok(answer), "{answer}");
    }
    // 0.5 is a number the grounds don't give; a plain zero before the point is not a leading zero.
    assert!(!ok("It needs 0.5 GB less than 16 GB."));
}

#[test]
fn natural_answers_in_seven_languages_are_not_withheld() {
    let langs: &[(&str, &[&str])] = &[
        (
            "en",
            &[
                "Your computer has 16 GB of memory.",
                "Qwen2.5-0.5B-Instruct is a good fit; the download is 491 MB.",
                "Expect about 33 tokens per second.",
                "You have 120 GB free, so space is not a problem.",
                "Ready means the model runs well on this Apple M2.",
                "The recommended model uses the Q4_K_M quantisation.",
                "Yes, it fits: 491 MB out of 120 GB free.",
                "You can also use your own key from OpenAI, Anthropic or Google.",
                "It runs locally, at roughly 33 tokens/s.",
                "With 16GB of RAM, the 0.5B model runs comfortably.",
            ],
        ),
        (
            "de",
            &[
                "Dein Computer hat 16 GB Arbeitsspeicher.",
                "Qwen2.5-0.5B-Instruct passt gut, der Download ist 491 MB gro\u{00DF}.",
                "Rechne mit etwa 33 Tokens pro Sekunde.",
                "Du hast 120 GB frei, Platz ist also kein Problem.",
                "\u{201E}Bereit\u{201C} hei\u{00DF}t, dass das Modell auf deinem Apple M2 gut l\u{00E4}uft.",
                "Das empfohlene Modell nutzt Q4_K_M.",
                "Ja, 491 MB passen locker in 120 GB freien Speicher.",
                "Du kannst auch deinen eigenen Schl\u{00FC}ssel von OpenAI, Anthropic oder Google nutzen.",
                "Es l\u{00E4}uft lokal mit rund 33 Tokens/s.",
                "Mit 16 GB RAM l\u{00E4}uft das 0,5B-Modell problemlos.",
            ],
        ),
        (
            "fr",
            &[
                "Votre ordinateur a 16 Go de m\u{00E9}moire.",
                "Qwen2.5-0.5B-Instruct convient bien : le t\u{00E9}l\u{00E9}chargement fait 491 Mo.",
                "Comptez environ 33 tokens par seconde.",
                "Vous avez 120 Go libres, l\u{2019}espace n\u{2019}est donc pas un probl\u{00E8}me.",
                "\u{00AB} Pr\u{00EA}t \u{00BB} veut dire que le mod\u{00E8}le tourne bien sur votre Apple M2.",
                "Le mod\u{00E8}le recommand\u{00E9} utilise Q4_K_M.",
                "Oui : 491 Mo sur 120 Go libres.",
                "Vous pouvez aussi utiliser votre propre cl\u{00E9} OpenAI, Anthropic ou Google.",
                "Il tourne en local, \u{00E0} environ 33 tokens/s.",
                "Avec 16 Go de RAM, le mod\u{00E8}le 0,5B tourne sans souci.",
            ],
        ),
        (
            "es",
            &[
                "Tu ordenador tiene 16 GB de memoria.",
                "Qwen2.5-0.5B-Instruct encaja bien: la descarga ocupa 491 MB.",
                "Cuenta con unos 33 tokens por segundo.",
                "Tienes 120 GB libres, as\u{00ED} que el espacio no es problema.",
                "\u{00AB}Listo\u{00BB} significa que el modelo funciona bien en tu Apple M2.",
                "El modelo recomendado usa Q4_K_M.",
                "S\u{00ED}: 491 MB de 120 GB libres.",
                "\u{00BF}Prefieres la nube? Puedes usar tu propia clave de OpenAI, Anthropic o Google.",
                "Funciona en local, a unos 33 tokens/s.",
                "Con 16 GB de RAM, el modelo de 0,5B va sobrado.",
            ],
        ),
        (
            "it",
            &[
                "Il tuo computer ha 16 GB di memoria.",
                "Qwen2.5-0.5B-Instruct va bene: il download \u{00E8} di 491 MB.",
                "Aspettati circa 33 token al secondo.",
                "Hai 120 GB liberi, quindi lo spazio non \u{00E8} un problema.",
                "\u{00AB}Pronto\u{00BB} significa che il modello funziona bene sul tuo Apple M2.",
                "Il modello consigliato usa Q4_K_M.",
                "S\u{00EC}: 491 MB su 120 GB liberi.",
                "Puoi anche usare la tua chiave di OpenAI, Anthropic o Google.",
                "Funziona in locale, a circa 33 token/s.",
                "Con 16 GB di RAM, il modello da 0,5B gira senza problemi.",
            ],
        ),
        (
            "ar",
            &[
                "يحتوي حاسوبك على ١٦ جيجابايت من الذاكرة.",
                "النموذج Qwen2.5-0.5B-Instruct مناسب، وحجم التنزيل ٤٩١ ميجابايت.",
                "توقّع نحو ٣٣ توكن في الثانية.",
                "لديك ١٢٠ جيجابايت متاحة، فالمساحة ليست مشكلة.",
                "«جاهز» يعني أن النموذج يعمل جيدًا على Apple M2.",
                "يستخدم النموذج الموصى به Q4_K_M.",
                "نعم، ٤٩١ ميجابايت من أصل ١٢٠ جيجابايت متاحة.",
                "يمكنك أيضًا استخدام مفتاحك من OpenAI أو Anthropic أو Google.",
                "يعمل محليًا بسرعة ٣٣ توكن في الثانية تقريبًا.",
                "مع ذاكرة ١٦ جيجابايت، يعمل نموذج 0.5B بسهولة.",
            ],
        ),
        (
            "fa",
            &[
                "کامپیوتر شما ۱۶ گیگابایت حافظه دارد.",
                "مدل Qwen2.5-0.5B-Instruct مناسب است و حجم دانلودش ۴۹۱ مگابایت است.",
                "حدود ۳۳ توکن در ثانیه انتظار داشته باشید.",
                "۱۲۰ گیگابایت فضای خالی دارید، پس جا مشکلی نیست.",
                "«آماده» یعنی مدل روی Apple M2 شما خوب اجرا می\u{200C}شود.",
                "مدل پیشنهادی از Q4_K_M استفاده می\u{200C}کند.",
                "بله، ۴۹۱ مگابایت از ۱۲۰ گیگابایت فضای خالی.",
                "می\u{200C}توانید از کلید خودتان در OpenAI، Anthropic یا Google هم استفاده کنید.",
                "به\u{200C}صورت محلی با حدود ۳۳ توکن در ثانیه اجرا می\u{200C}شود.",
                "با ۱۶ گیگ رم، مدل 0.5B راحت اجرا می\u{200C}شود.",
            ],
        ),
    ];
    let mut withheld = vec![];
    for (lang, answers) in langs {
        for a in *answers {
            if let Verdict::Withheld(v) = check(a, &[R, C], CAT) {
                withheld.push(format!("{lang}: {a} {v:?}"));
            }
        }
    }
    assert!(withheld.is_empty(), "{withheld:#?}");
}

#[test]
fn what_is_still_withheld_on_purpose() {
    // Arrows, emoji and the prime next to a letter or digit may change how it reads.
    for answer in [
        "Ready\u{2192}16 GB",
        "Done\u{2705} 16 GB",
        "16\u{2032} GB",
        "16 GB\u{2705}",
    ] {
        assert!(!ok(answer), "{answer}");
    }
}
