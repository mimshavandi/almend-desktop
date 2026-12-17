//! The setup helper's answer cards (ADR-0029 §2 and §4).
//!
//! A card is a short, reviewed answer kept as a Markdown file under `docs/user/setup/` and
//! compiled in, so the helper works offline. Plain code picks one to three cards for a
//! question by their keywords ([`pick`]); the model only rewrites them. The card's text holds
//! the facts of this computer as placeholders that [`render`] fills from the
//! [`SetupReport`](dn_models::setup::SetupReport), so a card never states a fact about this
//! computer that the report doesn't.
//!
//! The grounds the post-check reads ([`grounds`]) are the report as text ([`report_text`]) **and
//! the whole text of each picked card as rendered**, so a card's own words are facts the helper
//! may repeat. That is why [`Card::validate`], which runs when the cards load, lets a card hold
//! no fact of its own: no number, no model or family name, no term but a quantisation label.
//! The tests run every card, for every kind of computer, through `dn_setup_helper::check`.
//!
//! **Draft.** Every card and every keyword list is marked `review: draft` until the owner has
//! reviewed it (#1033). The cards are in English (ADR-0029 §4); the keywords are in English,
//! German, French, Spanish, Italian, Arabic and Persian. [`pick`] looks for the keywords of
//! all seven languages, so it doesn't need to know the language of the question.

mod card;
mod normal;
mod render;

pub use card::{Card, CardError, Lang, Review};
pub use render::{render, report_text};

use dn_models::setup::SetupReport;
use normal::normalise;
use std::sync::OnceLock;

/// At most this many cards are picked for a question.
pub const MAX_PICK: usize = 3;
/// Only this much of a question is read: it is untrusted text of any length.
const QUESTION_CHARS: usize = 1000;

macro_rules! card_files {
    ($($id:literal),* $(,)?) => {
        &[$(($id, include_str!(concat!("../../../docs/user/setup/", $id, ".md")))),*]
    };
}

/// The card files, in the order cards win a tie. A test fails when `docs/user/setup/` holds a
/// file that isn't listed here, or this lists one that isn't there.
pub const FILES: &[(&str, &str)] = card_files![
    "which-to-pick",
    "why-recommended",
    "fit-statuses",
    "quantisation",
    "free-disk",
    "where-models-run",
    "own-key",
    "node",
];

/// Every card, parsed and validated. The files are compiled in and tested, so a card that
/// doesn't pass is a bug of this crate, not of the person's computer.
pub fn cards() -> &'static [Card] {
    static CARDS: OnceLock<Vec<Card>> = OnceLock::new();
    CARDS.get_or_init(|| {
        let catalog = dn_models::catalog::Catalog::builtin();
        FILES
            .iter()
            .map(|(id, text)| {
                let card = Card::parse(id, text).unwrap_or_else(|e| panic!("{e}"));
                card.validate(&catalog).unwrap_or_else(|e| panic!("{e}"));
                card
            })
            .collect()
    })
}

/// Whether `keyword` (already normalised) is in `question` (too). A Latin keyword starts a
/// word. An Arabic-script keyword may be anywhere, because the language attaches prefixes
/// ("ال", "و") to words, and a space, a half-space or nothing are the same inside it ("می شود",
/// "می‌شود", "میشود"); one of fewer than four letters must be a whole word.
fn found(question: &str, keyword: &str) -> bool {
    let latin = keyword.starts_with(|c: char| c.is_ascii_alphanumeric());
    if latin {
        let q = question.as_bytes();
        return question
            .match_indices(keyword)
            .any(|(i, _)| i == 0 || q[i - 1] == b' ');
    }
    let squeezed: String = keyword.chars().filter(|c| *c != ' ').collect();
    if squeezed.chars().count() < 4 {
        let q = question.as_bytes();
        return question.match_indices(keyword).any(|(i, _)| {
            (i == 0 || q[i - 1] == b' ')
                && (i + keyword.len() == q.len() || q[i + keyword.len()] == b' ')
        });
    }
    let q: String = question.chars().filter(|c| *c != ' ').collect();
    q.contains(&squeezed)
}

/// One to three cards for `question`, the ones with the most keywords in it, ties in the
/// order of [`FILES`]. Empty when no keyword is in it: the helper then says it doesn't know
/// and points to Help (ADR-0029 §2).
pub fn pick(question: &str) -> Vec<&'static Card> {
    let q = normalise(&question.chars().take(QUESTION_CHARS).collect::<String>());
    let mut scored: Vec<(usize, usize)> = cards()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut seen: Vec<String> = vec![];
            for k in c.normalised() {
                if !seen.contains(&k) && found(&q, &k) {
                    seen.push(k);
                }
            }
            (i, seen.len())
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    scored.sort_by_key(|&(i, n)| (std::cmp::Reverse(n), i));
    scored
        .into_iter()
        .take(MAX_PICK)
        .map(|(i, _)| &cards()[i])
        .collect()
}

/// The texts the post-check is given as facts: the report, then the picked cards as rendered
/// for this computer.
pub fn grounds(report: &SetupReport, picked: &[&Card]) -> Vec<String> {
    let mut g = vec![report_text(report)];
    g.extend(picked.iter().map(|c| render(c, report)));
    g
}
