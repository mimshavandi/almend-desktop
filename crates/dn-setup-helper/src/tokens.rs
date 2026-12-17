//! Words and numbers of a folded text, and what kind of character each one is.

/// A character the reader sees as part of a letter: a combining accent or an Arabic mark.
/// (U+034F, the combining grapheme joiner, draws nothing and is not one.)
pub(crate) fn is_mark(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x034E | 0x0350..=0x036E
        | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670
        | 0x06D6..=0x06DC | 0x06DF..=0x06E8 | 0x06EA..=0x06ED)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || is_mark(c)
}

/// What a token is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// Digits only, with the separators between them ("16", "4.1", "1,024").
    Number,
    /// Letters and digits together ("qwen3", "16gb", "5k", "q4_k_m", "1e3").
    Mixed,
    /// Letters only.
    Word,
}

pub(crate) struct Tok {
    /// Position in the text, in characters.
    pub start: usize,
    pub end: usize,
    /// Lowercase, without combining marks.
    pub text: String,
    pub shape: Shape,
}

/// Splits `cs` into words and numbers. A dot or underscore stays inside a token when
/// letters or digits are on both sides ("qwen2.5", "q4_k_m"); a comma only between digits.
pub(crate) fn tokenize(cs: &[char]) -> Vec<Tok> {
    let n = cs.len();
    let mut out = vec![];
    let mut i = 0;
    while i < n {
        if !is_word_char(cs[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let mut text = String::new();
        let (mut digit, mut letter) = (false, false);
        loop {
            let c = cs[i];
            if !is_mark(c) {
                text.extend(c.to_lowercase());
                if c.is_ascii_digit() {
                    digit = true;
                } else if c.is_alphabetic() {
                    letter = true;
                }
            }
            i += 1;
            if i >= n {
                break;
            }
            let d = cs[i];
            let inner = i + 1 < n
                && is_word_char(c)
                && is_word_char(cs[i + 1])
                && match d {
                    '.' | '_' => true,
                    ',' => c.is_ascii_digit() && cs[i + 1].is_ascii_digit(),
                    _ => false,
                };
            if is_word_char(d) {
                continue;
            }
            if inner {
                text.push(d);
                i += 1;
                continue;
            }
            break;
        }
        // "12_8" has digits and no letters, but it is not a number: a code, as written.
        let plain = text
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ','));
        let shape = match (digit, letter) {
            (true, false) if plain => Shape::Number,
            (true, _) => Shape::Mixed,
            _ => Shape::Word,
        };
        out.push(Tok {
            start,
            end: i,
            text,
            shape,
        });
    }
    out
}

/// A number read one way, or not readable with certainty.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Num {
    Value(String),
    /// "1,024" or "1.024": a thousands separator or a decimal point, the text can't say.
    Ambiguous,
}

fn trim_zeros(int: &str, frac: &str) -> String {
    let int = int.trim_start_matches('0');
    let int = if int.is_empty() { "0" } else { int };
    let frac = frac.trim_end_matches('0');
    if frac.is_empty() {
        int.to_string()
    } else {
        format!("{int}.{frac}")
    }
}

/// Reads the text of a number token. One separator followed by exactly three digits is
/// ambiguous (so is any grouping by threes); one followed by one, two or four or more digits
/// is a decimal point; several dots are a version, kept as written.
pub(crate) fn parse_number(text: &str) -> Num {
    let seps: Vec<char> = text.chars().filter(|c| matches!(c, '.' | ',')).collect();
    if seps.is_empty() {
        return Num::Value(trim_zeros(text, ""));
    }
    let groups: Vec<&str> = text.split(['.', ',']).collect();
    if groups
        .iter()
        .any(|g| g.is_empty() || !g.chars().all(|c| c.is_ascii_digit()))
    {
        return Num::Ambiguous;
    }
    if seps.iter().any(|s| *s != seps[0]) {
        return Num::Ambiguous;
    }
    let threes = groups[1..].iter().all(|g| g.len() == 3);
    match seps.len() {
        1 if threes => Num::Ambiguous,
        1 => Num::Value(trim_zeros(groups[0], groups[1])),
        _ if threes => Num::Ambiguous,
        _ => Num::Value(text.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::fold;

    fn toks(text: &str) -> Vec<(String, Shape)> {
        tokenize(&fold(text))
            .into_iter()
            .map(|t| (t.text, t.shape))
            .collect()
    }

    #[test]
    fn tokens_keep_names_and_numbers_whole() {
        assert_eq!(
            toks("Qwen2.5-0.5B-Instruct (Q4_K_M)."),
            [
                ("qwen2.5".into(), Shape::Mixed),
                ("0.5b".into(), Shape::Mixed),
                ("instruct".into(), Shape::Word),
                ("q4_k_m".into(), Shape::Mixed),
            ]
        );
        assert_eq!(
            toks("16 GB, 1,024 and 4.1."),
            [
                ("16".into(), Shape::Number),
                ("gb".into(), Shape::Word),
                ("1,024".into(), Shape::Number),
                ("and".into(), Shape::Word),
                ("4.1".into(), Shape::Number),
            ]
        );
        assert_eq!(
            toks("8,16 end.Next"),
            [
                ("8,16".into(), Shape::Number),
                ("end.next".into(), Shape::Word),
            ]
        );
    }

    #[test]
    fn accents_are_part_of_the_word_and_not_of_its_text() {
        assert_eq!(toks("Qwe\u{0301}n3"), [("qwen3".into(), Shape::Mixed)]);
        // The grapheme joiner draws nothing: it splits the word instead.
        assert_eq!(
            toks("Lla\u{034F}ma"),
            [("lla".into(), Shape::Word), ("ma".into(), Shape::Word)]
        );
    }

    #[test]
    fn numbers_are_read_one_way_or_not_at_all() {
        assert_eq!(parse_number("16"), Num::Value("16".into()));
        assert_eq!(parse_number("007"), Num::Value("7".into()));
        assert_eq!(parse_number("1.5"), Num::Value("1.5".into()));
        assert_eq!(parse_number("1,5"), Num::Value("1.5".into()));
        assert_eq!(parse_number("8.0"), Num::Value("8".into()));
        assert_eq!(parse_number("0.25"), Num::Value("0.25".into()));
        assert_eq!(parse_number("3.14159"), Num::Value("3.14159".into()));
        assert_eq!(parse_number("4.1.2"), Num::Value("4.1.2".into()));
        for ambiguous in [
            "1,024",
            "1.024",
            "0.500",
            "1,234,567",
            "1.234.567",
            "1.024,5",
            "1,024.5",
        ] {
            assert_eq!(parse_number(ambiguous), Num::Ambiguous, "{ambiguous}");
        }
    }
}
