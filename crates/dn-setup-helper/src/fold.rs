//! Text as the checks read it: one spelling for digits and for a few Arabic letters, so "١٦",
//! "۱۶", "１６" and "16" are the same number. The fold maps one character to one character and
//! removes nothing, so a position in the folded text is a position in the answer, and an
//! invisible character is still there for the checks to refuse.

/// The digit a character stands for, if it is one: ASCII, Arabic-Indic, Persian or fullwidth.
fn digit_of(c: char) -> Option<char> {
    let n = match c {
        '0'..='9' => return Some(c),
        '\u{0660}'..='\u{0669}' => c as u32 - 0x0660,
        '\u{06F0}'..='\u{06F9}' => c as u32 - 0x06F0,
        '\u{FF10}'..='\u{FF19}' => c as u32 - 0xFF10,
        _ => return None,
    };
    char::from_digit(n, 10)
}

fn fold_char(c: char) -> char {
    if let Some(d) = digit_of(c) {
        return d;
    }
    match c {
        // Arabic and Persian separators and the percent sign.
        '\u{066B}' => '.',
        '\u{066C}' => ',',
        '\u{066A}' => '%',
        // Fullwidth forms of ASCII punctuation and letters.
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        // Arabic letters written the Persian way (kaf, yeh, heh) and alef forms.
        '\u{0643}' => '\u{06A9}',
        '\u{064A}' | '\u{0649}' => '\u{06CC}',
        '\u{0629}' | '\u{06BE}' => '\u{0647}',
        '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => '\u{0627}',
        _ => c,
    }
}

/// Folds `text`: the same characters, one for one.
pub(crate) fn fold(text: &str) -> Vec<char> {
    text.chars().map(fold_char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> String {
        fold(text).into_iter().collect()
    }

    #[test]
    fn digits_of_every_script_become_ascii() {
        assert_eq!(s("١٢٣ ۴۵۶ ７８９ 0"), "123 456 789 0");
    }

    #[test]
    fn separators_and_percent_are_mapped() {
        assert_eq!(s("١٬٠٢٤٫٥ ٪"), "1,024.5 %");
    }

    #[test]
    fn nothing_is_removed_and_positions_hold() {
        for text in [
            "9\u{200B}9 GB",
            "9\u{200C}9",
            "a\u{034F}b",
            "١٦ جيجابايت",
            "Lla\u{FE0F}ma",
        ] {
            assert_eq!(fold(text).len(), text.chars().count(), "{text:?}");
        }
        assert_eq!(s("9\u{200B}9"), "9\u{200B}9");
    }

    #[test]
    fn arabic_letters_are_written_the_persian_way() {
        assert_eq!(s("جيجابايت"), s("جیجابایت"));
        assert_eq!(s("الإصدار"), "الاصدار");
        assert_eq!(s("نسخة"), s("نسخه"));
    }
}
