// SPDX-License-Identifier: Elastic-2.0
//! The rules for an installed app's name (ADR-0024 §5): an app's window and shortcut carry
//! its name, so a name that could pass for Almend or for one of Almend's own screens is
//! refused. The person can edit the suggested name; these rules apply to what they typed.

use thiserror::Error;
use unicode_normalization::UnicodeNormalization;
use unicode_security::confusable_detection::skeleton;

/// Longest name, in characters.
pub const MAX_NAME_CHARS: usize = 40;

/// The words of the app's own screens (ADR-0024 §5), compared without case.
const SCREEN_WORDS: &[&str] = &["settings", "signin", "approve", "update", "permissions"];

#[derive(Debug, PartialEq, Eq, Error)]
pub enum NameError {
    #[error("Give the app a name.")]
    Empty,
    #[error("Use a name of at most {MAX_NAME_CHARS} characters.")]
    TooLong,
    #[error("Use a name without special characters.")]
    Control,
    #[error("Use a different name. “Almend” and the names of Almend's screens are taken.")]
    Reserved,
}

/// Most combining marks one letter may carry (accents need one or two; more is a stack).
const MAX_MARKS: usize = 2;

fn is_mark(c: char) -> bool {
    use unicode_general_category::{GeneralCategory as G, get_general_category};
    matches!(
        get_general_category(c),
        G::NonspacingMark | G::EnclosingMark | G::SpacingMark
    )
}

/// The name as it is compared with the reserved words, so look-alikes match them: NFKC
/// (fullwidth and compatibility forms become plain ones), the UTS #39 confusables skeleton
/// (Cyrillic "А" is "A"), combining marks dropped, lower case, and the look-alike digits and
/// signs read as letters ("Sett1ngs", "Upd4te"). "l" and "i" are one letter, because the
/// skeleton reads a capital "I" as "l". The skeleton reads capitals and lower case
/// differently, so a name has two forms (lower-cased before the skeleton and after it).
fn forms(name: &str) -> [String; 2] {
    let normal: String = name.nfkc().collect();
    let lower_first: String = normal.chars().flat_map(char::to_lowercase).collect();
    let skeleton_first: String = skeleton(&normal).flat_map(char::to_lowercase).collect();
    [fold(&lower_first), fold(&skeleton_first)]
}

fn fold(s: &str) -> String {
    skeleton(s)
        .flat_map(char::to_lowercase)
        .filter(|c| !is_mark(*c))
        .map(|c| match c {
            'l' | '1' | '|' => 'i',
            '0' => 'o',
            '3' => 'e',
            '4' | '@' => 'a',
            '5' | '$' => 's',
            '7' => 't',
            c => c,
        })
        .collect()
}

/// The name as it will be stored (trimmed, inner white space kept as one space), or why not.
pub fn check_name(raw: &str) -> Result<String, NameError> {
    let name = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(NameError::TooLong);
    }
    // Control, format (zero width, bidi) and private-use characters hide or reorder text.
    if name.chars().any(|c| {
        c.is_control()
            || matches!(c, '\u{200b}' | '\u{200d}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{e000}'..='\u{f8ff}'
                | '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e007f}' | '\u{2065}' | '\u{206a}'..='\u{206f}')
    }) {
        return Err(NameError::Control);
    }
    // The Persian half-space (ZWNJ, U+200C) is part of ordinary names, so it is allowed between
    // two letters: not first, not last, never twice in a row. The comparisons below read the
    // name without it, so "Set\u{200c}tings" is still "Settings".
    let chars: Vec<char> = name.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        if c == '\u{200c}' {
            let letter = |j: Option<usize>| {
                j.and_then(|j| chars.get(j))
                    .is_some_and(|c| c.is_alphabetic() || is_mark(*c))
            };
            if !letter(i.checked_sub(1)) || !chars.get(i + 1).is_some_and(|c| c.is_alphabetic()) {
                return Err(NameError::Control);
            }
        }
    }
    let shown = name;
    let name: String = shown.chars().filter(|&c| c != '\u{200c}').collect();
    // A stack of combining marks ("zalgo") hides the letters under it.
    let mut run = 0;
    for c in name.nfd() {
        run = if is_mark(c) { run + 1 } else { 0 };
        if run > MAX_MARKS {
            return Err(NameError::Control);
        }
    }
    let reserved_words: Vec<String> = SCREEN_WORDS.iter().map(|w| fold(w)).collect();
    let almend = fold("almend");
    for form in forms(&name) {
        let letters: String = form.chars().filter(|c| c.is_alphanumeric()).collect();
        if letters.contains(&almend) {
            return Err(NameError::Reserved);
        }
        // A screen's word as a word of the name ("Sign in", "Settings 2"), not a longer word
        // that merely contains it ("Updated notes" is fine).
        let words: Vec<&str> = form
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        if words.iter().any(|w| reserved_words.iter().any(|r| r == w))
            || words.windows(2).any(|p| p[0] == "sign" && p[1] == "in")
        {
            return Err(NameError::Reserved);
        }
    }
    Ok(shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_name_is_kept_with_white_space_tidied() {
        assert_eq!(check_name("  Snake   game ").unwrap(), "Snake game");
        assert_eq!(check_name("Tile puzzle 2").unwrap(), "Tile puzzle 2");
    }

    #[test]
    fn empty_and_long_names_are_refused() {
        assert_eq!(check_name("   "), Err(NameError::Empty));
        assert_eq!(check_name(&"a".repeat(41)), Err(NameError::TooLong));
        assert!(check_name(&"a".repeat(40)).is_ok());
    }

    #[test]
    fn almend_in_any_spelling_is_refused() {
        for n in [
            "Almend",
            "almend settings",
            "My ALMEND",
            "Al mend",
            "A.l.m.e.n.d",
            "Almend-App",
            "xalmendx",
        ] {
            assert_eq!(check_name(n), Err(NameError::Reserved), "{n}");
        }
    }

    #[test]
    fn the_words_of_almends_screens_are_refused() {
        for n in [
            "Settings",
            "Sign in",
            "sign-in",
            "SIGN IN",
            "Approve",
            "Permissions",
            "Update",
            "Settings 2",
            "Please sign in",
        ] {
            assert_eq!(check_name(n), Err(NameError::Reserved), "{n}");
        }
        for n in [
            "Updated notes",
            "Approval log",
            "Design settle",
            "Assigning",
        ] {
            assert!(check_name(n).is_ok(), "{n}");
        }
    }

    #[test]
    fn look_alikes_of_almend_and_the_screens_are_refused() {
        for n in [
            "\u{410}lmend",
            "\u{ff21}lmend",
            "Almend",
            "\u{3b1}lmend",
            "Alm\u{435}nd",
            "Sett1ngs",
            "Upd4te",
            "Permissi0ns",
            "\u{ff33}ign in",
            "S1gn  in",
            "Appr0ve",
            "Alm3nd",
            "A1mend",
            "AImend",
        ] {
            assert_eq!(check_name(n), Err(NameError::Reserved), "{n}");
        }
    }

    #[test]
    fn persian_arabic_and_hebrew_names_are_allowed() {
        // Persian with the half-space between letters.
        assert!(check_name("\u{62f}\u{641}\u{62a}\u{631}\u{686}\u{647}\u{200c}\u{6cc}\u{627}\u{62f}\u{62f}\u{627}\u{634}\u{62a}").is_ok());
        // Plain Arabic, and Arabic with shadda and fatha on one letter.
        assert!(check_name("\u{62f}\u{641}\u{62a}\u{631}").is_ok());
        assert!(check_name("\u{645}\u{62f}\u{651}\u{64e}\u{631}\u{633}\u{629}").is_ok());
        // Hebrew.
        assert!(check_name("\u{5e4}\u{5e0}\u{5e7}\u{5e1}").is_ok());
    }

    #[test]
    fn a_half_space_must_sit_between_two_letters() {
        for n in [
            "\u{200c}\u{62f}\u{641}",
            "\u{62f}\u{641}\u{200c}",
            "\u{62f}\u{200c}\u{200c}\u{641}",
            "a \u{200c}b",
            "a\u{200c} b",
            "\u{200c}",
        ] {
            assert_eq!(check_name(n), Err(NameError::Control), "{n:?}");
        }
        // The joiner, the direction marks and the zero-width space stay refused.
        for n in ["a\u{200d}b", "a\u{200e}b", "a\u{200f}b", "a\u{200b}b"] {
            assert_eq!(check_name(n), Err(NameError::Control), "{n:?}");
        }
    }

    #[test]
    fn a_half_space_does_not_hide_a_reserved_word() {
        for n in ["Set\u{200c}tings", "Al\u{200c}mend", "Sign\u{200c} in"] {
            let r = check_name(n);
            assert!(
                r == Err(NameError::Reserved) || r == Err(NameError::Control),
                "{n:?} {r:?}"
            );
        }
        assert_eq!(check_name("Set\u{200c}tings"), Err(NameError::Reserved));
    }

    #[test]
    fn a_stack_of_combining_marks_is_refused_but_an_accent_is_not() {
        let zalgo = format!("Sn{}ake", "\u{301}\u{302}\u{303}\u{304}");
        assert_eq!(check_name(&zalgo), Err(NameError::Control));
        assert!(check_name("Caf\u{e9}").is_ok());
        assert!(check_name("Cafe\u{301}").is_ok());
        assert!(check_name("Na\u{302}\u{301}me").is_ok());
    }

    #[test]
    fn hidden_and_reordering_characters_are_refused() {
        for n in [
            "Sna\u{200b}ke",
            "Sna\u{202e}ke",
            "Snake\u{0007}",
            "Sn\u{feff}ake",
            "\u{e000}Snake",
        ] {
            assert_eq!(check_name(n), Err(NameError::Control), "{n}");
        }
    }
}
