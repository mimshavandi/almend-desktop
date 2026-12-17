//! One spelling for questions and keywords, so a question typed without accents, with Arabic
//! letters in place of Persian ones, or with a half-space finds the same card. Nothing here
//! decides anything: it only makes two strings comparable.

/// Lowercase, no accents on Latin letters, Arabic letters written the Persian way, no Arabic
/// marks or tatweel, digits as ASCII, and every run of spaces, half-spaces and punctuation
/// (except `'`, `_` and `-` inside a word) as one space.
pub(crate) fn normalise(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = true;
    for c in text.chars() {
        let folded: Option<&str> = match c {
            'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'À' | 'Á' | 'Â' | 'Ä' | 'Ã' | 'Å' => {
                Some("a")
            }
            'ç' | 'Ç' => Some("c"),
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => Some("e"),
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => Some("i"),
            'ñ' | 'Ñ' => Some("n"),
            'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'Ò' | 'Ó' | 'Ô' | 'Ö' | 'Õ' => Some("o"),
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => Some("u"),
            'ß' => Some("ss"),
            'œ' | 'Œ' => Some("oe"),
            'æ' | 'Æ' => Some("ae"),
            // Arabic letters written the Persian way, and alef forms.
            '\u{0643}' => Some("\u{06A9}"),
            '\u{064A}' | '\u{0649}' => Some("\u{06CC}"),
            '\u{0629}' | '\u{06BE}' | '\u{06C0}' | '\u{06C1}' => Some("\u{0647}"),
            '\u{0622}' | '\u{0623}' | '\u{0625}' | '\u{0671}' => Some("\u{0627}"),
            // Tatweel and the Arabic marks (tashkeel, dagger alef).
            '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}' => Some(""),
            // Combining accents.
            '\u{0300}'..='\u{036F}' => Some(""),
            _ => None,
        };
        if let Some(f) = folded {
            if !f.is_empty() {
                out.push_str(f);
                space = false;
            }
            continue;
        }
        let digit = match c {
            '\u{0660}'..='\u{0669}' => char::from_digit(c as u32 - 0x0660, 10),
            '\u{06F0}'..='\u{06F9}' => char::from_digit(c as u32 - 0x06F0, 10),
            _ => None,
        };
        if let Some(d) = digit {
            out.push(d);
            space = false;
        } else if c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '_' | '-') {
            let c = if c == '\u{2019}' { '\'' } else { c };
            // Lowercasing can add a mark ("İ" is "i" and a dot above): the marks are dropped.
            out.extend(
                c.to_lowercase()
                    .filter(|l| !('\u{0300}'..='\u{036F}').contains(l)),
            );
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::normalise;

    #[test]
    fn accents_case_and_spaces_are_folded() {
        assert_eq!(
            normalise("  Qu'est-ce QUE   la Quantisation ? "),
            "qu'est-ce que la quantisation"
        );
        assert_eq!(
            normalise("Größe, Schlüssel; Pression mémoire"),
            "grosse schlussel pression memoire"
        );
        assert_eq!(normalise("¿Cuánto espacio?"), "cuanto espacio");
        assert_eq!(normalise("l\u{2019}espace"), "l'espace");
    }

    #[test]
    fn heh_forms_and_a_dotted_capital_i_are_folded() {
        assert_eq!(normalise("خانۀ"), normalise("خانه"));
        assert_eq!(normalise("مدرسة"), normalise("مدرسه"));
        assert_eq!(normalise("\u{0130}"), "i");
    }

    #[test]
    fn arabic_and_persian_are_one_spelling() {
        assert_eq!(normalise("مفتاح"), normalise("مفتاح"));
        assert_eq!(normalise("كيف"), normalise("کیف"));
        assert_eq!(normalise("آماده"), normalise("اماده"));
        assert_eq!(normalise("می\u{200C}شود"), "می شود");
        assert_eq!(normalise("جَاهِزٌ"), normalise("جاهز"));
        assert_eq!(normalise("ـــمفتاح"), "مفتاح");
        assert_eq!(normalise("۸ و ٨"), "8 و 8");
    }
}
