//! Which of a provider's listed models can chat. A provider's models API
//! lists everything the key can reach: embedding, speech, image and moderation models too.
//! Only models that answer a chat are kept, so the model picker offers nothing that can't.

use crate::adapter::{ModelInfo, ProviderKind};

/// Parts of an OpenAI or Gemini model id that mark a model that doesn't chat through the
/// endpoint Almend uses (speech, images, embeddings, moderation, realtime, search-only).
const NOT_CHAT: &[&str] = &[
    "embed",
    "tts",
    "transcribe",
    "whisper",
    "dall-e",
    "image",
    "imagen",
    "audio",
    "realtime",
    "live",
    "moderation",
    "instruct",
    "search",
    "aqa",
    "veo",
];

/// OpenAI chat model families: everything else `/v1/models` lists (davinci, babbage,
/// sora, computer-use…) is for another endpoint.
const OPENAI_CHAT: &[&str] = &["gpt-", "chatgpt-", "o1", "o3", "o4"];

/// The models in `models` that can chat, sorted by id. Anthropic lists only chat models.
pub fn chat_models(kind: ProviderKind, models: Vec<ModelInfo>) -> Vec<ModelInfo> {
    let not_chat = |id: &str| NOT_CHAT.iter().any(|p| id.contains(p));
    let mut out: Vec<ModelInfo> = models
        .into_iter()
        .filter(|m| match kind {
            ProviderKind::Anthropic => true,
            ProviderKind::OpenAi => {
                OPENAI_CHAT.iter().any(|p| m.id.starts_with(p)) && !not_chat(&m.id)
            }
            ProviderKind::Gemini => {
                m.methods.iter().any(|x| x == "generateContent") && !not_chat(&m.id)
            }
            ProviderKind::OpenAiCompatible => m.embedding != Some(true),
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, methods: &[&str]) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            display_name: None,
            context_window: None,
            methods: methods.iter().map(|s| s.to_string()).collect(),
            tool_calls: None,
            embedding: None,
            runs_remotely: None,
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
        ]
        .map(|id| m(id, &[]));
        assert_eq!(
            ids(chat_models(ProviderKind::OpenAi, listed.into())),
            ["gpt-5-mini", "gpt-5.2", "o4-mini"]
        );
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
