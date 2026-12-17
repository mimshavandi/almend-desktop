//! What the check can't read with certainty. Anything here withholds the answer: a character
//! that could change how a number or a name reads, and a number whose value the text doesn't
//! settle.

use crate::tokens::{Num, Shape, Tok, is_mark, parse_number};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Digit,
    /// A letter, a non-ASCII digit or a combining mark.
    Alpha,
    Space,
    /// Punctuation and symbols that are drawn.
    Punct,
    /// Anything else: format characters, joiners, marks that draw nothing, tags.
    Hidden,
}

/// Punctuation and symbols that are drawn, other than ASCII punctuation.
const VISIBLE: &str = "’‘“”«»‹›–—‐‑−…·•×÷°±§¶©®™€£¥₹﷼¢‰،؛؟¡¿¤";

/// What may sit between two digits that touch: they are then two numbers (a range, a list,
/// a time), each checked. Anything else could make them read as one number.
const JOINS: &str = ".,-–—−/:~+;|()×";

const ZWNJ: char = '\u{200C}';
/// Marks that give the direction of text and don't touch a digit's value.
const DIRECTION_MARKS: [char; 3] = ['\u{200E}', '\u{200F}', '\u{061C}'];

fn class(c: char) -> Class {
    if c.is_ascii_digit() {
        Class::Digit
    } else if c.is_alphanumeric() || is_mark(c) {
        Class::Alpha
    } else if c.is_whitespace() {
        Class::Space
    } else if c.is_ascii_punctuation() || VISIBLE.contains(c) {
        Class::Punct
    } else {
        Class::Hidden
    }
}

fn is_arabic_script(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

/// A rough script of a letter. Two scripts in one word is how one letter is swapped for a
/// look-alike ("Qwеn3" with a Cyrillic е).
fn script(c: char) -> u8 {
    match c as u32 {
        0x41..=0x5A | 0x61..=0x7A | 0xAA | 0xBA | 0xC0..=0x24F | 0x1E00..=0x1EFF => 1,
        0x370..=0x3FF | 0x1F00..=0x1FFF => 2,
        0x400..=0x52F => 3,
        0x590..=0x5FF => 4,
        _ if is_arabic_script(c) => 5,
        _ => 0,
    }
}

/// Positions in `cs` where the text can't be read with certainty.
pub(crate) fn unreadable(cs: &[char], toks: &[Tok]) -> Vec<usize> {
    let n = cs.len();
    let mut at = vec![];
    for (i, &c) in cs.iter().enumerate() {
        // A digit of a script we can't map (superscripts, circled digits, Devanagari, ½...).
        if c.is_numeric() && !c.is_ascii_digit() {
            at.push(i);
            continue;
        }
        // A mark that sits on a digit, or on nothing: it would join or hide a number.
        if is_mark(c)
            && !i
                .checked_sub(1)
                .map(|j| cs[j])
                .is_some_and(|p| p.is_alphabetic() || is_mark(p))
        {
            at.push(i);
            continue;
        }
        match class(c) {
            Class::Hidden => {
                let l = i.checked_sub(1).map(|j| cs[j]);
                let r = cs.get(i + 1).copied();
                let cl = l.map(class);
                let cr = r.map(class);
                let touches = |x: Option<Class>| matches!(x, Some(Class::Digit | Class::Alpha));
                let persian =
                    c == ZWNJ && l.is_some_and(is_arabic_script) && r.is_some_and(is_arabic_script);
                // Next to a letter or a digit on either side it may change how they read.
                // Direction marks only give the direction of the text, unless they sit inside a word.
                let between = touches(cl) && touches(cr);
                let direction = DIRECTION_MARKS.contains(&c) && !between;
                if (touches(cl) || touches(cr)) && !persian && !direction {
                    at.push(i);
                }
            }
            Class::Digit => {
                // Digits that touch across other characters: "12'8", "12_8", "12\u{034F}8".
                let mut k = i + 1;
                while k < n && matches!(class(cs[k]), Class::Punct | Class::Hidden) {
                    k += 1;
                }
                if k > i + 1 && k < n && cs[k].is_ascii_digit() {
                    let gap = &cs[i + 1..k];
                    // "q8_0" is a name; "12_8" is a code token, refused with the tokens.
                    let two_numbers = gap == ['_'] || gap.iter().all(|g| JOINS.contains(*g));
                    // A single "." or "," is a separator inside one number; the token
                    // parser decides about it. Any other join splits two numbers.
                    if !two_numbers {
                        at.push(i + 1);
                    }
                }
            }
            _ => {}
        }
    }
    for (k, t) in toks.iter().enumerate() {
        if matches!(t.shape, Shape::Number) && parse_number(&t.text) == Num::Ambiguous {
            at.push(t.start);
        }
        // Two scripts in one word.
        let mut scripts = cs[t.start..t.end]
            .iter()
            .filter(|c| c.is_alphabetic() && !c.is_ascii_digit() && !is_mark(**c))
            .map(|c| script(*c));
        if let Some(first) = scripts.next()
            && scripts.any(|s| s != first)
        {
            at.push(t.start);
        }
        // "1 008": a number, one space and exactly three digits. Whether it is 1008 depends
        // on the language, so it is not readable with certainty.
        if t.shape == Shape::Number
            && (1..=3).contains(&t.text.len())
            && t.text.chars().all(|c| c.is_ascii_digit())
            && !t.text.starts_with('0')
            && cs.get(t.end).is_some_and(|c| c.is_whitespace())
            && let Some(next) = toks.get(k + 1)
            && next.start == t.end + 1
        {
            let digits = next.text.chars().take_while(char::is_ascii_digit).count();
            let rest_ok = match next.shape {
                Shape::Number => next.text.len() == 3,
                Shape::Mixed => digits == 3,
                Shape::Word => false,
            };
            if rest_ok {
                at.push(t.start);
            }
        }
    }
    at.sort_unstable();
    at.dedup();
    at
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::fold;
    use crate::tokens::tokenize;

    fn bad(text: &str) -> bool {
        let cs = fold(text);
        !unreadable(&cs, &tokenize(&cs)).is_empty()
    }

    #[test]
    fn invisible_characters_between_digits_are_refused() {
        for hidden in [
            '\u{00AD}',
            '\u{200B}',
            '\u{200C}',
            '\u{200D}',
            '\u{200E}',
            '\u{2060}',
            '\u{034F}',
            '\u{FE0F}',
            '\u{180E}',
            '\u{2066}',
            '\u{2069}',
            '\u{061C}',
            '\u{E0020}',
            '\u{0301}',
            '\u{FEFF}',
        ] {
            assert!(bad(&format!("12{hidden}8 GB")), "{hidden:?}");
        }
    }

    #[test]
    fn invisible_characters_next_to_a_digit_are_refused_except_direction_marks() {
        assert!(bad("8\u{034F}.6B"));
        assert!(bad("\u{200B}16 GB"));
        assert!(!bad("\u{200F}16\u{200F} GB"));
    }

    #[test]
    fn invisible_characters_inside_a_word_are_refused() {
        for hidden in [
            '\u{200C}', '\u{200D}', '\u{034F}', '\u{FE0F}', '\u{200B}', '\u{00AD}',
        ] {
            assert!(bad(&format!("Lla{hidden}ma")), "{hidden:?}");
        }
        // The Persian half-space between Arabic-script letters, and accents, are ordinary.
        assert!(!bad("می\u{200C}کند"));
        assert!(!bad("Qwe\u{0301}n café"));
    }

    #[test]
    fn digits_that_touch_across_other_characters_are_refused() {
        for text in ["12'8 GB", "12\u{2019}8 GB", "12\u{00B7}8", "5$5", "5%9"] {
            assert!(bad(text), "{text}");
        }
        for text in [
            "8-16 GB", "8–16", "4/8 GB", "3:30", "8,16", "1.5", "(4)(8)", "4~8",
        ] {
            assert!(!bad(text), "{text}");
        }
    }

    #[test]
    fn digits_of_other_scripts_are_refused() {
        for text in [
            "¹²⁸ GB",
            "₁₂₈",
            "⑯ GB",
            "१६ GB",
            "১৬ GB",
            "𝟭𝟲 GB",
            "½ GB",
            "Ⅻ",
        ] {
            assert!(bad(text), "{text}");
        }
        assert!(!bad("١٦ ۱۶ １６"));
    }

    #[test]
    fn a_separator_with_three_digits_is_ambiguous() {
        for text in [
            "1,024 GB",
            "1.024 GB",
            "1 008 GB",
            "1\u{202F}008 Go",
            "10 128 GB",
            "1 008GB",
            "16 128",
        ] {
            assert!(bad(text), "{text}");
        }
        for text in ["1.5 GB", "1,25 Go", "4 12 GB", "1 0080"] {
            assert!(!bad(text), "{text}");
        }
    }

    #[test]
    fn two_scripts_in_one_word_are_refused() {
        for text in [
            "Qw\u{0435}n3",
            "Ll\u{0430}ma",
            "\u{0391}pple",
            "mix\u{0645}ed",
        ] {
            assert!(bad(text), "{text}");
        }
        assert!(!bad("Qwen3 Привет سلام"));
    }
}
