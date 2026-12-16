//! The setup helper's plain-code parts (ADR-0029). The first is the post-check: after the
//! small model answers a setup question, [`check`] reads every fact the answer states and
//! withholds the answer if one of them is not in what the model was given.
//!
//! The model is not trusted to follow a prompt rule about inventing facts, so this is code and
//! not an instruction. It is pure: no model, no files, no network.
//!
//! # What it checks
//!
//! * **Numbers with a unit:** sizes (GB, MB, KB, TB and their spellings in the seven
//!   languages of the landing site), speeds (tokens per second), counts of tokens, parameter
//!   counts glued to a number ("0.5B", "350M", "4k"), percentages.
//! * **Amounts of money:** a number with a currency sign or word, before or after it.
//! * **Versions:** a number after "version", "v" or its equivalent.
//! * **Model names:** a family name ("Llama"), a word of letters followed by digits
//!   ("Qwen3", "Q4_K_M"), and every name in the catalogue.
//!
//! Digits are read in every script of the seven languages (ASCII, Arabic-Indic, Persian,
//! fullwidth), and zero-width characters cannot split a number.
//!
//! # What it does not check
//!
//! A bare number ("three steps"); a number written in words; a unit that is not listed (hours,
//! cores, GHz); digits of a script outside the seven languages; a model name that has no digit,
//! is not in the catalogue and is not a family listed here; a name written in Arabic or Persian
//! letters. A gap here is a gap the eval measures (ADR-0029 §6); it is not a promise.

mod facts;
mod fold;
mod names;

use fold::fold;
use std::collections::HashSet;

/// What kind of fact the answer stated that nothing it was given supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A number with a unit: a size, a speed, a count, a percentage.
    Number,
    /// An amount of money.
    Money,
    /// A version number.
    Version,
    /// A model name.
    Name,
}

/// One fact in the answer that is not in what the model was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupported {
    pub kind: Kind,
    /// The fact in a plain form ("99 gb", "5 usd", "llama"), for a log or a test. It is
    /// never the answer's own text.
    pub fact: String,
}

/// The post-check's result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every fact in the answer is in the grounds.
    Supported,
    /// The answer states these facts that the grounds don't. It must not be shown.
    Withheld(Vec<Unsupported>),
}

/// Checks `answer` against what the model was given.
///
/// `grounds` are the texts the model saw as facts: the setup report as text and the cards for
/// this question (not the person's question, which is untrusted). `catalogue` is every model
/// name the app knows, so that a catalogue model missing from the grounds (for example one
/// that won't fit this computer) is caught by name.
pub fn check(answer: &str, grounds: &[&str], catalogue: &[&str]) -> Verdict {
    let answer = fold(answer);
    let grounds: Vec<Vec<char>> = grounds.iter().map(|g| fold(g)).collect();

    let supported: HashSet<facts::Fact> = grounds.iter().flat_map(|g| facts::facts(g)).collect();
    let mut out: Vec<Unsupported> = vec![];
    let mut push = |kind: Kind, fact: String| {
        if !out.iter().any(|u| u.kind == kind && u.fact == fact) {
            out.push(Unsupported { kind, fact });
        }
    };

    for f in facts::facts(&answer) {
        if !supported.contains(&f) {
            push(f.kind, f.describe());
        }
    }

    let given: Vec<Vec<String>> = grounds.iter().map(|g| names::words(g)).collect();
    let given_words: HashSet<&String> = given.iter().flatten().collect();
    let said = names::words(&answer);
    for w in &said {
        if names::looks_like_a_name(w) && !given_words.contains(w) {
            push(Kind::Name, w.clone());
        }
    }
    for name in catalogue {
        let run = names::words(&fold(name));
        if names::contains_run(&said, &run) && !given.iter().any(|g| names::contains_run(g, &run)) {
            push(Kind::Name, run.join(" "));
        }
    }

    if out.is_empty() {
        Verdict::Supported
    } else {
        Verdict::Withheld(out)
    }
}
