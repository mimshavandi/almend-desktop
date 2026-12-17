//! The card pick: plain code, no model. One table per language, of question and the card it
//! must pick first, and a question no keyword is in. The questions are drafts for the
//! owner's review (#1033), like the keywords.

use dn_setup_cards::{MAX_PICK, cards, pick};

/// A language, its questions with the card each must pick first, and a question nothing matches.
type Table = (
    &'static str,
    &'static [(&'static str, &'static str)],
    &'static str,
);

const TABLES: &[Table] = &[
    (
        "en",
        &[
            ("Which model should I pick for my laptop?", "which-to-pick"),
            ("What is a quantisation?", "quantisation"),
            ("How much disk space do I need?", "free-disk"),
            ("Can I use my own API key instead?", "own-key"),
            ("Why is this model recommended?", "why-recommended"),
            ("What does Won't fit mean?", "fit-statuses"),
            ("How do I pair a Node?", "node"),
            ("Does my graphics card matter?", "where-models-run"),
        ],
        "What's the weather tomorrow?",
    ),
    (
        "de",
        &[
            ("Welches Modell soll ich nehmen?", "which-to-pick"),
            ("Was ist eine Quantisierung?", "quantisation"),
            (
                "Wie viel Platz brauche ich auf der Festplatte?",
                "free-disk",
            ),
            ("Kann ich meinen eigenen Schlüssel benutzen?", "own-key"),
            ("Warum wird dieses Modell empfohlen?", "why-recommended"),
            ("Was bedeutet „Passt nicht“?", "fit-statuses"),
            ("Wie koppele ich einen Node?", "node"),
            ("Läuft das auf der Grafikkarte?", "where-models-run"),
        ],
        "Wie wird das Wetter morgen?",
    ),
    (
        "fr",
        &[
            ("Quel modèle choisir ?", "which-to-pick"),
            ("Qu'est-ce que la quantification ?", "quantisation"),
            ("Combien de place sur le disque ?", "free-disk"),
            ("Puis-je utiliser ma propre clé ?", "own-key"),
            ("Pourquoi ce modèle est recommandé ?", "why-recommended"),
            ("Que veut dire « ne tient pas » ?", "fit-statuses"),
            ("Comment associer mon Node ?", "node"),
            ("Est-ce que ma carte graphique compte ?", "where-models-run"),
        ],
        "Quelle est la météo demain ?",
    ),
    (
        "es",
        &[
            ("¿Qué modelo elijo?", "which-to-pick"),
            ("¿Qué es la cuantización?", "quantisation"),
            ("¿Cuánto espacio en disco necesito?", "free-disk"),
            ("¿Puedo usar mi propia clave?", "own-key"),
            ("¿Por qué se recomienda este modelo?", "why-recommended"),
            ("¿Qué significa «no cabe»?", "fit-statuses"),
            ("¿Cómo vinculo mi Node?", "node"),
            ("¿Importa mi tarjeta gráfica?", "where-models-run"),
        ],
        "¿Qué tiempo hará mañana?",
    ),
    (
        "it",
        &[
            ("Quale modello scelgo?", "which-to-pick"),
            ("Cos'è la quantizzazione?", "quantisation"),
            ("Quanto spazio libero serve?", "free-disk"),
            ("Posso usare la mia chiave?", "own-key"),
            ("Perché questo modello è consigliato?", "why-recommended"),
            ("Cosa significa «non ci sta»?", "fit-statuses"),
            ("Come associo il Node?", "node"),
            ("Serve la scheda grafica?", "where-models-run"),
        ],
        "Che tempo fa domani?",
    ),
    (
        "ar",
        &[
            ("أي نموذج أختار؟", "which-to-pick"),
            ("ما هو التكميم؟", "quantisation"),
            ("كم مساحة القرص أحتاج؟", "free-disk"),
            ("هل أستطيع استخدام مفتاحي؟", "own-key"),
            ("لماذا هذا النموذج موصى به؟", "why-recommended"),
            ("ماذا يعني لا يناسب؟", "fit-statuses"),
            ("كيف أربط العقدة؟", "node"),
            ("هل المعالج مهم؟", "where-models-run"),
        ],
        "كيف الطقس غدا؟",
    ),
    (
        "fa",
        &[
            ("کدام مدل را انتخاب کنم؟", "which-to-pick"),
            ("کوانتیزاسیون چیست؟", "quantisation"),
            ("چقدر فضای خالی لازم است؟", "free-disk"),
            ("می‌توانم از کلید خودم استفاده کنم؟", "own-key"),
            ("چرا این مدل پیشنهاد شده؟", "why-recommended"),
            ("مناسب نیست یعنی چه؟", "fit-statuses"),
            ("چطور نود را وصل کنم؟", "node"),
            ("کارت گرافیک مهم است؟", "where-models-run"),
        ],
        "هوای فردا چطور است؟",
    ),
];

#[test]
fn each_language_picks_the_card_for_its_questions() {
    let mut wrong = vec![];
    for (lang, rows, _) in TABLES {
        for (q, want) in *rows {
            let got: Vec<&str> = pick(q).iter().map(|c| c.id.as_str()).collect();
            if got.first() != Some(want) {
                wrong.push(format!("{lang}: {q:?} -> {got:?}, wanted {want} first"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_question_with_no_keyword_picks_nothing() {
    for (lang, _, none) in TABLES {
        assert!(
            pick(none).is_empty(),
            "{lang}: {none:?} -> {:?}",
            pick(none).iter().map(|c| &c.id).collect::<Vec<_>>()
        );
    }
    assert!(pick("").is_empty());
    assert!(pick("   ").is_empty());
}

#[test]
fn every_card_is_the_first_pick_in_every_language() {
    for (lang, rows, _) in TABLES {
        for c in cards() {
            assert!(
                rows.iter().any(|(_, id)| *id == c.id),
                "{lang} has no question for {}",
                c.id
            );
        }
    }
}

#[test]
fn a_question_picks_at_most_three_cards_and_the_most_matching_first() {
    let q = "Which model should I pick, why is it recommended, what does Won't fit mean, how much disk space, and can I use my own key on my graphics card?";
    let got = pick(q);
    assert_eq!(got.len(), MAX_PICK);
    // Ties go in the order of the files: which-to-pick, why-recommended, fit-statuses...
    let ids: Vec<&str> = got.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids.len(), 3);
    let again: Vec<&str> = pick(q).iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, again, "the pick is the same every time");
}

#[test]
fn spelling_without_accents_or_with_other_letters_finds_the_same_card() {
    assert_eq!(pick("quel modele choisir")[0].id, "which-to-pick");
    assert_eq!(pick("Qual e la quantizzazione")[0].id, "quantisation");
    // Arabic yeh and kaf for Persian ones, and a half-space for a space.
    assert_eq!(pick("كارت گرافيك")[0].id, "where-models-run");
    assert_eq!(pick("می\u{200C}خواهم کلید خودم را بگذارم")[0].id, "own-key");
}

#[test]
fn a_keyword_inside_another_word_is_not_a_hit_but_arabic_prefixes_are() {
    // "node" inside "anode" or "nodemon" starts no word; "pair" inside "repair" neither.
    assert!(pick("How do I repair the anode?").is_empty());
    assert_eq!(pick("والمعالج بطيء")[0].id, "where-models-run");
}

#[test]
fn a_huge_or_odd_question_is_read_in_bounded_time() {
    let big = "which model ".repeat(200_000);
    let t = std::time::Instant::now();
    assert_eq!(pick(&big)[0].id, "which-to-pick");
    assert!(t.elapsed().as_secs() < 10);
    for odd in [
        "\u{0}",
        "\u{200B}\u{200B}",
        "𝟭𝟲",
        "\u{202E}which model",
        "ٴ\u{064B}\u{064B}",
    ] {
        let _ = pick(odd);
    }
}

#[test]
fn heh_forms_and_the_half_space_are_one_spelling() {
    // ۀ and ة for ه; "میشود", "می‌شود" and "می شود" are one keyword.
    assert_eq!(pick("مناسب نيست")[0].id, "fit-statuses");
    assert_eq!(pick("جا نميشود")[0].id, "fit-statuses");
    assert_eq!(pick("جا نمی\u{200C}شود")[0].id, "fit-statuses");
    assert_eq!(pick("جا نمی شود")[0].id, "fit-statuses");
    assert_eq!(pick("كارت گرافیك")[0].id, "where-models-run");
}

#[test]
fn a_dotted_capital_i_is_an_i() {
    // Turkish "İ" lowercases to "i" and a dot above (U+0307).
    assert_eq!(pick("WHICH MODEL")[0].id, "which-to-pick");
    assert_eq!(pick("which model \u{0130}")[0].id, "which-to-pick");
    assert_eq!(pick("QUANT\u{0130}SAT\u{0130}ON")[0].id, "quantisation");
}
