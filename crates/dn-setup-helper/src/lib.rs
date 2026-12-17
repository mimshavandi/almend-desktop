//! The setup helper's plain-code parts (ADR-0029). The first is the post-check: after the
//! small model answers a setup question, [`check`] withholds the answer unless everything it
//! states can be read with certainty and is in what the model was given.
//!
//! The model is not trusted to follow a prompt rule about inventing facts, so this is code and
//! not an instruction. It is pure: no model, no files, no network. It **fails closed**: a
//! shape it doesn't recognise withholds the answer instead of letting it through.
//!
//! # What an answer must satisfy
//!
//! 1. **Every number equals a number in the grounds,** whatever surrounds it: a size, a
//!    speed, a price, a version, a range, a list, a list marker. Three or more digits with a
//!    separator ("1,024", "1.024", "1 008") are ambiguous and withheld.
//! 2. **Every token of letters and digits is in the grounds as written** ("qwen3-0.6b",
//!    "16gb", "5k", "1e3", "o3"): model names, quantisations, sizes glued to a unit and codes.
//! 3. **Units, money and versions also keep their meaning:** a number the grounds give in GB
//!    is not 8 TB, 8 dollars or version 8.
//! 4. **No family or catalogue model that the grounds don't name.** Families without digits
//!    ("Llama") come from a short list; every catalogue name is checked whole.
//! 5. **Nothing it can't read:** a digit of a script outside the seven languages, an
//!    invisible character between or next to digits or inside a word, digits that touch across
//!    an apostrophe or underscore, a word of two scripts (a look-alike letter).
//!
//! Also withheld: a "/" between digits unless the grounds hold the same text (Persian writes
//! a decimal point as "/", so "۱۲۰/۱۶" reads as 120.16); a "-" or "+" glued to a number the
//! grounds don't write with it; a number with a leading zero ("016"); and any character
//! reference ("&half;", "&#8203;"). In a token of digits and letters the number it starts with
//! is read one way, so "0,5B" and "0.5b" are the same size.
//!
//! Digits of ASCII, Arabic-Indic, Persian and fullwidth form are the same number.
//!
//! # Rendering
//!
//! The check reads text, not what a Markdown or HTML renderer would draw from it. The panel
//! must show an answer as plain text (ADR-0029 §2: no Markdown, no HTML); an answer that is
//! shown through the chat's Markdown component could draw "16&half; GB" as 16½ even though
//! the check withholds it only as an unreadable character reference.
//!
//! # The grounds contract
//!
//! The grounds are rendered by the app. They must write numbers **with no thousands
//! separator and at most two decimals** ("1024", "0.5", "4.1"), so that a number in an answer
//! is either found there or isn't. A number in the grounds that is itself ambiguous ("1,024")
//! is never matched.
//!
//! # What it does not catch
//!
//! A number written in words ("sixteen"); a fact with no number and no name ("it's free",
//! "it works offline"); a model name with no digit that is neither a listed family nor in the
//! catalogue; a name in Arabic or Persian letters; a wrong claim built only from numbers the
//! grounds do give (the right numbers in the wrong sentence). The eval measures these (ADR-0029
//! §6). It also withholds more than it must: a list marker "1." or "step 2" is a number the
//! grounds don't give, so an answer with one is withheld unless the grounds hold it too.

mod facts;
mod fold;
mod names;
mod scan;
mod tokens;

use fold::fold;
use std::collections::HashSet;
use tokens::{Num, Shape, Tok, parse_number, tokenize};

/// What kind of problem the post-check found in the answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A number, or a token of digits and letters that starts with one ("16gb", "5k"), that
    /// the grounds don't give.
    Number,
    /// An amount of money the grounds don't give.
    Money,
    /// A version number the grounds don't give.
    Version,
    /// A model name or a code the grounds don't give.
    Name,
    /// Something the check can't read with certainty: see the crate docs.
    Unreadable,
}

/// One place in the answer the post-check does not accept. It carries no text of the answer:
/// the answer is untrusted and may hold anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub kind: Kind,
    /// Where it starts, in characters (Unicode scalar values) from the start of the answer.
    pub at: usize,
}

/// The post-check's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Everything in the answer is readable and in the grounds.
    Supported,
    /// The answer must not be shown.
    Withheld(Vec<Unsupported>),
}

/// The number a token of digits and letters starts with, and the rest ("0,5b" is "0,5" and "b").
fn split_lead(text: &str) -> (&str, &str) {
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',')))
        .unwrap_or(text.len());
    let lead = text[..end].trim_end_matches(['.', ',']);
    (lead, &text[lead.len()..])
}

/// A token of digits and letters as it is compared: the number it starts with is read one way
/// ("0,5b" and "0.5b" are the same size), the rest as written. `None` when that number is
/// ambiguous ("1,024gb").
fn canonical_mixed(text: &str) -> Option<String> {
    let (lead, rest) = split_lead(text);
    if lead.is_empty() {
        return Some(text.to_string());
    }
    match parse_number(lead) {
        Num::Value(v) => Some(format!("{v}{rest}")),
        Num::Ambiguous => None,
    }
}

/// What the grounds say, as sets to look things up in.
#[derive(Default)]
struct Given {
    numbers: HashSet<String>,
    mixed: HashSet<String>,
    words: HashSet<String>,
}

impl Given {
    fn add(&mut self, cs: &[char], toks: &[Tok]) {
        for (k, t) in toks.iter().enumerate() {
            match t.shape {
                Shape::Number => {
                    if let Num::Value(v) = parse_number(&t.text) {
                        self.numbers.insert(v);
                    }
                    // "16 GB" also gives "16gb": the same fact, glued.
                    if let Some(next) = toks.get(k + 1)
                        && next.shape == Shape::Word
                        && cs[t.end..next.start].iter().all(|c| c.is_whitespace())
                        && let Some(c) = canonical_mixed(&format!("{}{}", t.text, next.text))
                    {
                        self.mixed.insert(c);
                    }
                }
                Shape::Mixed => {
                    self.mixed.insert(t.text.clone());
                    // "16gb" gives the number 16, "0.5b" gives 0.5.
                    let (lead, _) = split_lead(&t.text);
                    if !lead.is_empty()
                        && let Num::Value(v) = parse_number(lead)
                    {
                        self.numbers.insert(v);
                    }
                    if let Some(c) = canonical_mixed(&t.text) {
                        self.mixed.insert(c);
                    }
                }
                Shape::Word => {
                    self.words.insert(t.text.clone());
                }
            }
        }
    }
}

/// Checks `answer` against what the model was given.
///
/// `grounds` are the texts the model saw as facts: the setup report as text and the cards for
/// this question (not the person's question, which is untrusted), rendered as the crate docs
/// say. `catalogue` is every model name the app knows, so that a catalogue model missing from
/// the grounds (for example one that won't fit this computer) is caught by name.
pub fn check(answer: &str, grounds: &[&str], catalogue: &[&str]) -> Verdict {
    let a = fold(answer);
    let a_toks = tokenize(&a);
    let g: Vec<Vec<char>> = grounds.iter().map(|t| fold(t)).collect();
    let g_toks: Vec<Vec<Tok>> = g.iter().map(|cs| tokenize(cs)).collect();

    let mut given = Given::default();
    for (cs, toks) in g.iter().zip(&g_toks) {
        given.add(cs, toks);
    }
    let given_facts: HashSet<facts::Fact> = g
        .iter()
        .flat_map(|cs| facts::facts(cs))
        .map(|(f, _)| f)
        .collect();

    let mut out: Vec<Unsupported> = vec![];
    let mut seen: HashSet<(Kind, usize)> = HashSet::new();
    let mut push = |kind: Kind, at: usize| {
        if seen.insert((kind, at)) {
            out.push(Unsupported { kind, at });
        }
    };

    for at in scan::unreadable(&a, &a_toks) {
        push(Kind::Unreadable, at);
    }
    // "120/16" reads as 120.16 in Persian: only as the grounds write it. "-16" is not 16.
    for (at, text) in scan::fractions(&a)
        .into_iter()
        .chain(scan::signed(&a, &a_toks))
    {
        if !g.iter().any(|cs| scan::contains_whole(cs, &text)) {
            push(
                if text[0].is_ascii_digit() {
                    Kind::Unreadable
                } else {
                    Kind::Number
                },
                at,
            );
        }
    }
    for t in &a_toks {
        match t.shape {
            Shape::Number => {
                if let Num::Value(v) = parse_number(&t.text)
                    && !given.numbers.contains(&v)
                {
                    push(Kind::Number, t.start);
                }
            }
            Shape::Mixed => {
                if !canonical_mixed(&t.text).is_some_and(|c| given.mixed.contains(&c)) {
                    let number = t.text.starts_with(|c: char| c.is_ascii_digit());
                    push(if number { Kind::Number } else { Kind::Name }, t.start);
                }
            }
            Shape::Word => {
                if names::FAMILIES.contains(&t.text.as_str()) && !given.words.contains(&t.text) {
                    push(Kind::Name, t.start);
                }
            }
        }
    }
    for (f, at) in facts::facts(&a) {
        if !given_facts.contains(&f) {
            push(f.kind, at);
        }
    }
    for name in catalogue {
        let run = tokenize(&fold(name));
        if let Some(i) = names::find_run(&a_toks, &run)
            && !g_toks
                .iter()
                .any(|toks| names::find_run(toks, &run).is_some())
        {
            push(Kind::Name, a_toks[i].start);
        }
    }

    out.sort_by_key(|u| u.at);
    if out.is_empty() {
        Verdict::Supported
    } else {
        Verdict::Withheld(out)
    }
}
