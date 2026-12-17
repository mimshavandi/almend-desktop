//! A card file: a header of `key: value` lines between `---` lines, then one paragraph.

use crate::normal::normalise;

/// The seven languages of ADR-0029 §4.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    En,
    De,
    Fr,
    Es,
    It,
    Ar,
    Fa,
}

impl Lang {
    pub const ALL: [Lang; 7] = [
        Lang::En,
        Lang::De,
        Lang::Fr,
        Lang::Es,
        Lang::It,
        Lang::Ar,
        Lang::Fa,
    ];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::It => "it",
            Lang::Ar => "ar",
            Lang::Fa => "fa",
        }
    }
}

/// Whether the keywords and text of a card were reviewed by the owner (#1033).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Review {
    Draft,
    Reviewed,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CardError {
    #[error("card {id}: the header is missing or not closed with ---")]
    Header { id: String },
    #[error("card {id}: header line {line:?} is not `key: value`")]
    Line { id: String, line: String },
    #[error("card {id}: unknown header key {key:?}")]
    Key { id: String, key: String },
    #[error("card {id}: {key} is missing")]
    Missing { id: String, key: &'static str },
    #[error("card {id}: review must be `draft` or `reviewed`, not {value:?}")]
    Review { id: String, value: String },
    #[error("card {id}: `from` must be a page of the user guide, not {from:?}")]
    From { id: String, from: String },
    #[error("card {id}: term {term:?} is not a quantisation label such as Q4_K_M")]
    Term { id: String, term: String },
    #[error(
        "card {id}: the body states a number, a model or a name of its own; facts come from the report"
    )]
    OwnFact { id: String },
    #[error(
        "card {id}: the body writes a number as the word {word:?}; the post-check can't read number words"
    )]
    NumberWord { id: String, word: String },
    #[error("card {id}: it names {model:?}, which is not in the catalogue")]
    UnknownModel { id: String, model: String },
    #[error("card {id}: the body must be one paragraph on one line")]
    Body { id: String },
    #[error("card {id}: unknown placeholder {{{name}}}")]
    Placeholder { id: String, name: String },
    #[error("card {id}: {{small_note}} may only end the card")]
    SmallNote { id: String },
    #[error("card {id}: a keyword is shorter than two letters: {keyword:?}")]
    ShortKeyword { id: String, keyword: String },
}

pub(crate) const PLACEHOLDERS: [&str; 4] =
    ["ram", "where_models_run", "disk_sentence", "small_note"];

#[derive(Clone, Debug)]
pub struct Card {
    /// The file name without `.md`.
    pub id: String,
    pub title: String,
    /// The page of the user guide this card comes from, relative to `docs/user/`, with an
    /// optional `#heading`. The app draws the link, and only to its own Help (ADR-0029 §2).
    pub from: String,
    pub review: Review,
    /// Words the body may use that are not facts about this computer. Only quantisation labels
    /// such as `Q4_K_M` are allowed ([`Card::validate`]).
    pub terms: Vec<String>,
    /// Catalogue ids of the models the card names; each must be in `catalog.json`.
    pub models: Vec<String>,
    /// The answer, with `{placeholders}` for facts of the setup report.
    pub body: String,
    pub(crate) keywords: Vec<(Lang, Vec<String>)>,
}

impl Card {
    /// The keywords of `lang`, as written.
    pub fn keywords(&self, lang: Lang) -> &[String] {
        self.keywords
            .iter()
            .find(|(l, _)| *l == lang)
            .map_or(&[], |(_, k)| k)
    }

    /// The keywords of `lang` as questions are compared with them.
    pub(crate) fn normalised(&self) -> impl Iterator<Item = String> + '_ {
        self.keywords
            .iter()
            .flat_map(|(_, k)| k.iter().map(|w| normalise(w)))
    }

    pub fn parse(id: &str, text: &str) -> Result<Card, CardError> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some("---") {
            return Err(CardError::Header { id: id.into() });
        }
        let (mut title, mut from, mut review) = (None, None, None);
        let (mut terms, mut models) = (vec![], vec![]);
        let mut keywords: Vec<(Lang, Vec<String>)> = vec![];
        let mut closed = false;
        for line in lines.by_ref() {
            if line.trim() == "---" {
                closed = true;
                break;
            }
            let Some((key, value)) = line.split_once(':') else {
                return Err(CardError::Line {
                    id: id.into(),
                    line: line.into(),
                });
            };
            let (key, value) = (key.trim(), value.trim());
            let list = || -> Vec<String> {
                value
                    .split('|')
                    .map(|w| w.trim().to_string())
                    .filter(|w| !w.is_empty())
                    .collect()
            };
            match key {
                "title" => title = Some(value.to_string()),
                "from" => from = Some(value.to_string()),
                "review" => {
                    review = Some(match value {
                        "draft" => Review::Draft,
                        "reviewed" => Review::Reviewed,
                        other => {
                            return Err(CardError::Review {
                                id: id.into(),
                                value: other.into(),
                            });
                        }
                    })
                }
                "terms" => terms = list(),
                "models" => models = list(),
                k if k.starts_with("keywords-") => {
                    let lang = Lang::ALL
                        .iter()
                        .find(|l| k["keywords-".len()..] == *l.code());
                    let Some(lang) = lang else {
                        return Err(CardError::Key {
                            id: id.into(),
                            key: k.into(),
                        });
                    };
                    keywords.push((*lang, list()));
                }
                other => {
                    return Err(CardError::Key {
                        id: id.into(),
                        key: other.into(),
                    });
                }
            }
        }
        if !closed {
            return Err(CardError::Header { id: id.into() });
        }
        let body = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        if body.is_empty() || body.contains('\n') {
            return Err(CardError::Body { id: id.into() });
        }
        let missing = |key| CardError::Missing { id: id.into(), key };
        let card = Card {
            id: id.into(),
            title: title.ok_or_else(|| missing("title"))?,
            from: from.ok_or_else(|| missing("from"))?,
            review: review.ok_or_else(|| missing("review"))?,
            terms,
            models,
            body,
            keywords,
        };
        for lang in Lang::ALL {
            if card.keywords(lang).is_empty() {
                return Err(missing_keywords(id, lang));
            }
        }
        card.check_placeholders()?;
        for (_, words) in &card.keywords {
            for w in words {
                if normalise(w).chars().count() < 2 {
                    return Err(CardError::ShortKeyword {
                        id: id.into(),
                        keyword: w.clone(),
                    });
                }
            }
        }
        Ok(card)
    }

    /// What a card must satisfy beyond its shape. The card's own text is one of the grounds the
    /// post-check reads (`grounds`), so anything a card says is something the helper may repeat:
    ///
    /// - `from` is a page of the user guide: no `..`, no `:`, no `\\`, no leading `/`;
    /// - every `models` id is in the catalogue;
    /// - every term is a quantisation label (`Q4_K_M`), a closed shape, never a number with a
    ///   unit or a name;
    /// - the body, with its placeholders and terms taken out, passes the post-check with no
    ///   grounds at all: no number, no model or family name, no catalogue model, nothing
    ///   unreadable. Facts about this computer come only through the placeholders.
    pub fn validate(&self, catalog: &dn_models::catalog::Catalog) -> Result<(), CardError> {
        if self.from.is_empty()
            || self.from.contains("..")
            || self.from.contains(':')
            || self.from.contains('\\')
            || self.from.starts_with('/')
        {
            return Err(CardError::From {
                id: self.id.clone(),
                from: self.from.clone(),
            });
        }
        if let Some(model) = self.models.iter().find(|m| catalog.get(m).is_none()) {
            return Err(CardError::UnknownModel {
                id: self.id.clone(),
                model: model.clone(),
            });
        }
        if let Some(term) = self.terms.iter().find(|t| !is_quant_label(t)) {
            return Err(CardError::Term {
                id: self.id.clone(),
                term: term.clone(),
            });
        }
        let mut own = self.body.clone();
        for p in PLACEHOLDERS {
            own = own.replace(&format!("{{{p}}}"), " ");
        }
        for t in &self.terms {
            own = own.replace(t.as_str(), " ");
        }
        let names: Vec<&str> = catalog.models.iter().map(|m| m.name.as_str()).collect();
        if !matches!(
            dn_setup_helper::check(&own, &[], &names),
            dn_setup_helper::Verdict::Supported
        ) {
            return Err(CardError::OwnFact {
                id: self.id.clone(),
            });
        }
        // `check` reads digits, not words: "eight gigabytes" would pass it.
        if let Some(word) = number_word(&own) {
            return Err(CardError::NumberWord {
                id: self.id.clone(),
                word,
            });
        }
        Ok(())
    }

    fn check_placeholders(&self) -> Result<(), CardError> {
        let mut rest = self.body.as_str();
        while let Some(open) = rest.find('{') {
            let after = &rest[open + 1..];
            let name = after.split('}').next().unwrap_or("");
            if !after.contains('}') || !PLACEHOLDERS.contains(&name) {
                return Err(CardError::Placeholder {
                    id: self.id.clone(),
                    name: name.into(),
                });
            }
            if name == "small_note" && after.len() != name.len() + 1 {
                return Err(CardError::SmallNote {
                    id: self.id.clone(),
                });
            }
            rest = &after[name.len() + 1..];
        }
        Ok(())
    }
}

/// Words that state a number or an amount. Cards are English (ADR-0029 §6), so English is
/// enough for bodies. Ordinals ("first") and "none" state no amount and are left out.
const NUMBER_WORDS: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "dozen",
    "dozens",
    "hundred",
    "hundreds",
    "thousand",
    "thousands",
    "million",
    "millions",
    "billion",
    "billions",
    "half",
    "quarter",
    "twice",
    "double",
    "triple",
    "couple",
];

/// The first number word in `text`, as a whole word ("someone" holds none; "twenty-one" does).
fn number_word(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_alphabetic())
        .map(str::to_lowercase)
        .find(|w| NUMBER_WORDS.contains(&w.as_str()))
}

/// `Q4_K_M`, `Q5_K_S`: the one shape of term a card may use.
fn is_quant_label(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 6
        && b[0] == b'Q'
        && b[1].is_ascii_digit()
        && &b[2..5] == b"_K_"
        && matches!(b[5], b'M' | b'S' | b'L')
}

fn missing_keywords(id: &str, lang: Lang) -> CardError {
    CardError::Missing {
        id: id.into(),
        key: match lang {
            Lang::En => "keywords-en",
            Lang::De => "keywords-de",
            Lang::Fr => "keywords-fr",
            Lang::Es => "keywords-es",
            Lang::It => "keywords-it",
            Lang::Ar => "keywords-ar",
            Lang::Fa => "keywords-fa",
        },
    }
}
