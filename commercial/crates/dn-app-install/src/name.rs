// SPDX-License-Identifier: Elastic-2.0
//! The rules for an installed app's name (ADR-0024 §5): an app's window and shortcut carry
//! its name, so a name that could pass for Almend or for one of Almend's own screens is
//! refused. The person can edit the suggested name; these rules apply to what they typed.

use thiserror::Error;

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
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{e000}'..='\u{f8ff}'
                    | '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{180e}' | '\u{3164}'
                    | '\u{fe00}'..='\u{fe0f}' | '\u{e0000}'..='\u{e007f}' | '\u{2065}' | '\u{206a}'..='\u{206f}')
    }) {
        return Err(NameError::Control);
    }
    let squashed: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect();
    if squashed.contains("almend") {
        return Err(NameError::Reserved);
    }
    // A screen's word as a word of the name ("Sign in", "Settings 2"), not a longer word that
    // merely contains it ("Updated notes" is fine).
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.iter().any(|w| SCREEN_WORDS.contains(&w.as_str()))
        || words.windows(2).any(|p| p[0] == "sign" && p[1] == "in")
    {
        return Err(NameError::Reserved);
    }
    Ok(name)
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
            "Almend-Pro",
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
