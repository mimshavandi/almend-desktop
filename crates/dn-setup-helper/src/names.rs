//! Model names in a text: the words that look like one, and the catalogue's own names.

/// Model families we have met. A word on this list is a model name even with no digit in it;
/// the catalogue's names (passed to `check`) catch the ones that are not here.
const FAMILIES: &[&str] = &[
    "llama",
    "tinyllama",
    "codellama",
    "mistral",
    "mixtral",
    "gemma",
    "qwen",
    "phi",
    "granite",
    "smollm",
    "lfm",
    "gpt",
    "chatgpt",
    "claude",
    "gemini",
    "deepseek",
    "falcon",
    "grok",
    "copilot",
    "vicuna",
    "zephyr",
    "starcoder",
    "stablelm",
    "nemotron",
    "minicpm",
    "internlm",
    "glm",
    "kimi",
];

/// The words of a folded text, lowercase. A dot or underscore stays inside a word when
/// letters or digits are on both sides ("qwen2.5", "q4_k_m"); everything else splits.
pub(crate) fn words(cs: &[char]) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for (i, &c) in cs.iter().enumerate() {
        let inside = matches!(c, '.' | '_')
            && !cur.is_empty()
            && cs.get(i + 1).is_some_and(|n| n.is_alphanumeric());
        if c.is_alphanumeric() || inside {
            cur.extend(c.to_lowercase());
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn is_ascii_word(w: &str) -> bool {
    w.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
}

/// A word that names a model: a family, or letters followed by digits ("qwen3", "q4_k_m",
/// "llama3.2"). A version written "v2.1" is a version, not a name.
pub(crate) fn looks_like_a_name(w: &str) -> bool {
    if !is_ascii_word(w) {
        return false;
    }
    if FAMILIES.contains(&w) {
        return true;
    }
    let starts_with_letter = w.starts_with(|c: char| c.is_ascii_lowercase());
    let has_digit = w.chars().any(|c| c.is_ascii_digit());
    let is_version = w
        .strip_prefix('v')
        .is_some_and(|r| !r.is_empty() && r.chars().all(|c| c.is_ascii_digit() || c == '.'));
    starts_with_letter && has_digit && w.len() >= 3 && !is_version
}

/// Whether `needle` is a run of consecutive words of `hay`.
pub(crate) fn contains_run(hay: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && hay.windows(needle.len()).any(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::fold;

    fn w(text: &str) -> Vec<String> {
        words(&fold(text))
    }

    #[test]
    fn words_keep_names_whole() {
        assert_eq!(
            w("Qwen2.5-0.5B-Instruct (Q4_K_M)."),
            ["qwen2.5", "0.5b", "instruct", "q4_k_m"]
        );
        assert_eq!(w("granite-4.0-350m"), ["granite", "4.0", "350m"]);
    }

    #[test]
    fn what_looks_like_a_name() {
        for yes in ["llama", "qwen3", "q4_k_m", "llama3.2", "gpt4o", "granite"] {
            assert!(looks_like_a_name(yes), "{yes}");
        }
        for no in [
            "memory",
            "16gb",
            "0.5b",
            "v2.1",
            "m2",
            "gb",
            "ذاکره",
            "instruct",
        ] {
            assert!(!looks_like_a_name(no), "{no}");
        }
    }

    #[test]
    fn runs_of_words() {
        let hay = w("use Qwen3-0.6B or Qwen2.5-0.5B-Instruct");
        assert!(contains_run(&hay, &w("Qwen3 0.6B")) || contains_run(&hay, &w("qwen3-0.6b")));
        assert!(contains_run(&hay, &w("Qwen2.5-0.5B-Instruct")));
        assert!(!contains_run(&hay, &w("Qwen2.5-7B-Instruct")));
        assert!(!contains_run(&hay, &[]));
    }
}
