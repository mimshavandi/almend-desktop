//! Text as the checks read it: one spelling for digits, letters and invisible characters, so
//! "١٦", "۱۶", "１６" and "16" are the same number and a zero-width character can't split one.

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

/// Folds `text` to the form every check reads. Case is kept (a few units are case-sensitive).
pub(crate) fn fold(text: &str) -> Vec<char> {
    let chars: Vec<char> = text.chars().collect();
    let mut out: Vec<char> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let mapped = if let Some(d) = digit_of(c) {
            d
        } else {
            match c {
                // Characters that draw nothing, or only change direction or style.
                '\u{200B}'
                | '\u{200D}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{FEFF}'
                | '\u{00AD}'
                | '\u{0640}'
                | '\u{064B}'..='\u{065F}'
                | '\u{0670}' => continue,
                // The Persian half-space joins two halves of a word; inside a number it would
                // split what the reader sees as one.
                '\u{200C}' => {
                    let inside_number = out.last().is_some_and(char::is_ascii_digit)
                        && chars.get(i + 1).copied().and_then(digit_of).is_some();
                    if inside_number {
                        continue;
                    }
                    ' '
                }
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
        };
        out.push(mapped);
    }
    out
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
    fn invisible_characters_cannot_split_a_number() {
        assert_eq!(s("9\u{200B}9 GB"), "99 GB");
        assert_eq!(s("9\u{200E}9"), "99");
        assert_eq!(s("9\u{200C}9"), "99");
        assert_eq!(s("a\u{200C}b"), "a b");
    }

    #[test]
    fn arabic_letters_are_written_the_persian_way() {
        assert_eq!(s("جيجابايت"), s("جیجابایت"));
        assert_eq!(s("الإصدار"), "الاصدار");
        assert_eq!(s("نسخة"), s("نسخه"));
    }
}
