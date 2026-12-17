//! Model names: the families we have met, and the catalogue's own names. (A name with digits
//! in it is caught as a token with letters and digits, `check`.)

use crate::tokens::Tok;

/// Model families we have met. A word on this list is a model name even with no digit in it;
/// the catalogue's names (passed to `check`) catch the ones that are not here.
pub(crate) const FAMILIES: &[&str] = &[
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

/// Where `needle` (a catalogue name) starts in `hay`, as a run of consecutive tokens.
pub(crate) fn find_run(hay: &[Tok], needle: &[Tok]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    hay.windows(needle.len())
        .position(|w| w.iter().zip(needle).all(|(a, b)| a.text == b.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fold::fold;
    use crate::tokens::tokenize;

    fn t(text: &str) -> Vec<Tok> {
        tokenize(&fold(text))
    }

    #[test]
    fn runs_of_tokens() {
        let hay = t("use Qwen3-0.6B or Qwen2.5-0.5B-Instruct");
        assert_eq!(find_run(&hay, &t("qwen3 0.6b")), Some(1));
        assert_eq!(find_run(&hay, &t("Qwen2.5-0.5B-Instruct")), Some(4));
        assert_eq!(find_run(&hay, &t("Qwen2.5-7B-Instruct")), None);
        assert_eq!(find_run(&hay, &[]), None);
    }
}
