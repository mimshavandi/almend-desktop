//! Which of a provider's listed models can chat. A provider's models API
//! lists everything the key can reach: embedding, speech, image and moderation models too.
//! Only models that answer a chat are kept, so the model picker offers nothing that can't.

use crate::adapter::{ModelInfo, ProviderKind};

/// Dash-separated words of an OpenAI or Gemini model id that mark a model for another
/// kind of output or endpoint: speech, transcription, images, realtime audio, moderation,
/// completions-only (`instruct`) and Chat Completions-only search models. A whole word must
/// match, so a future chat model whose name merely contains one of these letters is kept.
/// OpenAI's `/v1/models` has no capability fields, so its ids are all there is to go on.
const NOT_CHAT_WORDS: &[&str] = &[
    "tts",
    "transcribe",
    "audio",
    "image",
    "realtime",
    "moderation",
    "instruct",
    "search",
    "embedding",
];

/// OpenAI chat model families. OpenAI chats go through the Responses API (`responses.rs`),
/// which also serves the Responses-only `-pro` and codex models, so those are kept.
/// Everything else `/v1/models` lists (davinci, babbage, sora, computer-use…) is for another
/// endpoint.
const OPENAI_CHAT: &[&str] = &["gpt-", "chatgpt-", "o1", "o3", "o4", "codex-"];

/// The longest model id kept from a provider's list.
pub const MAX_MODEL_ID: usize = 128;

/// Whether `id`, as a provider listed it, is fit to store and show: 1 to [`MAX_MODEL_ID`]
/// characters of ASCII letters, digits and `.-_:/`. Ids come from the network, so anything
/// else (spaces, control or look-alike characters, markup) is skipped, never cleaned up.
pub fn valid_model_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_MODEL_ID
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:/".contains(&b))
}

fn has_word(id: &str, words: &[&str]) -> bool {
    id.split('-').any(|w| words.contains(&w))
}

/// Deep research models need a search or file tool on every request, which Almend doesn't
/// send: left out on purpose.
fn deep_research(id: &str) -> bool {
    id.contains("-deep-research")
}

/// For a dated snapshot id (`gpt-4.1-2025-04-14`, `claude-sonnet-4-5-20250929`), the name it
/// is a version of (`gpt-4.1`); `None` for any other id.
pub fn dated_alias(id: &str) -> Option<&str> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (head, tail) = id.rsplit_once('-')?;
    if tail.len() == 8 && digits(tail) {
        return Some(head).filter(|h| !h.is_empty());
    }
    let (head, day) = (head, tail);
    let (head, month) = head.rsplit_once('-')?;
    let (head, year) = head.rsplit_once('-')?;
    (year.len() == 4
        && digits(year)
        && month.len() == 2
        && digits(month)
        && day.len() == 2
        && digits(day)
        && !head.is_empty())
    .then_some(head)
}

/// The models in `models` that can chat through Almend's adapter for `kind`, sorted by id.
/// Ids that fail [`valid_model_id`] are skipped. Anthropic lists only chat models; Gemini
/// says which models answer `generateContent`.
pub fn chat_models(kind: ProviderKind, models: Vec<ModelInfo>) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = models
        .into_iter()
        .filter(|m| valid_model_id(&m.id))
        .filter(|m| match kind {
            ProviderKind::Anthropic => true,
            ProviderKind::OpenAi => {
                OPENAI_CHAT.iter().any(|p| m.id.starts_with(p))
                    && !has_word(&m.id, NOT_CHAT_WORDS)
                    && !deep_research(&m.id)
            }
            ProviderKind::Gemini => {
                m.methods.iter().any(|x| x == "generateContent") && !has_word(&m.id, NOT_CHAT_WORDS)
            }
            ProviderKind::OpenAiCompatible => m.embedding != Some(true),
            // Moonshot lists only its chat models.
            ProviderKind::Moonshot => true,
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dated_snapshots_name_the_model_they_are_a_version_of() {
        assert_eq!(dated_alias("gpt-4.1-2025-04-14"), Some("gpt-4.1"));
        assert_eq!(
            dated_alias("claude-sonnet-4-5-20250929"),
            Some("claude-sonnet-4-5")
        );
        assert_eq!(dated_alias("gpt-4.1"), None);
        assert_eq!(dated_alias("gpt-4o-mini"), None);
        assert_eq!(dated_alias("o3-2025"), None);
        assert_eq!(dated_alias("2025-04-14"), None);
        assert_eq!(dated_alias("gemini-2.0-flash-001"), None);
    }

    fn m(id: &str, methods: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            display_name: None,
            context_window: None,
            methods: methods.iter().map(|s| s.to_string()).collect(),
            tool_calls: None,
            embedding: None,
            vision: None,
            runs_remotely: None,
            thinking_levels: vec![],
        }
    }

    fn ids(v: Vec<ModelInfo>) -> Vec<String> {
        v.into_iter().map(|m| m.id).collect()
    }

    #[test]
    fn openai_keeps_only_chat_models() {
        let listed = [
            "gpt-5.2",
            "text-embedding-3-large",
            "gpt-4o-mini-tts",
            "whisper-1",
            "dall-e-3",
            "gpt-image-1",
            "omni-moderation-latest",
            "gpt-4o-realtime-preview",
            "gpt-4o-audio-preview",
            "gpt-3.5-turbo-instruct",
            "gpt-4o-search-preview",
            "o4-mini",
            "davinci-002",
            "sora-2",
            "gpt-5-mini",
            "o3",
            "o1-pro",
            "o3-pro",
            "gpt-4.1",
            "chatgpt-4o-latest",
            "gpt-5-pro",
            "gpt-5-codex",
            "codex-mini-latest",
            "o3-deep-research",
            "o4-mini-deep-research",
            "computer-use-preview",
            "gpt-5-search-api",
        ]
        .map(|id| m(id, &[]));
        assert_eq!(
            ids(chat_models(ProviderKind::OpenAi, listed.into())),
            [
                "chatgpt-4o-latest",
                "codex-mini-latest",
                "gpt-4.1",
                "gpt-5-codex",
                "gpt-5-mini",
                "gpt-5-pro",
                "gpt-5.2",
                "o1-pro",
                "o3",
                "o3-pro",
                "o4-mini",
            ]
        );
    }

    #[test]
    fn a_word_inside_a_name_does_not_drop_a_chat_model() {
        // "live", "imagery", "researcher": not whole words from the list.
        let listed = ["gpt-6-live", "gpt-6-imagery", "o5-researcher"].map(|id| m(id, &[]));
        assert_eq!(
            ids(chat_models(ProviderKind::OpenAi, listed.into())),
            ["gpt-6-imagery", "gpt-6-live"]
        );
    }

    #[test]
    fn ids_that_are_too_long_or_have_odd_characters_are_skipped() {
        let long = format!("gpt-{}", "a".repeat(MAX_MODEL_ID));
        let listed = vec![
            m("claude-ok", &[]),
            m(&long, &[]),
            m("claude bad", &[]),
            m("claude-<b>", &[]),
            m("claude-\u{202e}x", &[]),
            m("", &[]),
        ];
        assert_eq!(
            ids(chat_models(ProviderKind::Anthropic, listed)),
            ["claude-ok"]
        );
        assert!(valid_model_id("models/gemini-3-pro"));
        assert!(valid_model_id("qwen3:30b-a3b"));
    }

    #[test]
    fn gemini_keeps_models_that_generate_content() {
        let listed = vec![
            m("gemini-3-pro", &["generateContent", "countTokens"]),
            m("gemini-embedding-001", &["embedContent"]),
            m("gemini-2.5-flash-preview-tts", &["generateContent"]),
            m("gemini-2.5-flash-image", &["generateContent"]),
            m("imagen-4.0-generate-001", &["predict"]),
        ];
        assert_eq!(
            ids(chat_models(ProviderKind::Gemini, listed)),
            ["gemini-3-pro"]
        );
    }

    #[test]
    fn anthropic_keeps_every_model() {
        let listed = vec![m("claude-sonnet-5-5", &[]), m("claude-opus-5-5", &[])];
        assert_eq!(
            ids(chat_models(ProviderKind::Anthropic, listed)),
            ["claude-opus-5-5", "claude-sonnet-5-5"]
        );
    }
}
