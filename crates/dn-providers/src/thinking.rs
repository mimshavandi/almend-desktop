//! The thinking levels each hosted model really accepts, for the per-chat thinking level
//! (`ChatRequest::thinking`). Lists come from each vendor's published per-model tables; a
//! level not in a model's list is refused before anything is sent, never changed quietly.

use crate::adapter::ProviderKind;
use crate::anthropic::{ClaudeThinking, claude_thinking};
use crate::http::unavailable;
use crate::policy::is_reasoning_model;
use dn_core::CoreError;
use dn_core::chat::{ChatRequest, ThinkingLevel};

use ThinkingLevel::*;

/// The levels the adapter sends for `model_id`, lowest first. Empty: the model has no
/// thinking control here (it doesn't think, or Almend can't set it on that server).
pub fn thinking_levels(kind: ProviderKind, model_id: &str) -> Vec<ThinkingLevel> {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m).to_string();
    match kind {
        ProviderKind::Anthropic => match claude_thinking(&m) {
            ClaudeThinking::None => vec![],
            ClaudeThinking::Budget => vec![Off, Low, Medium, High],
            ClaudeThinking::Adaptive { can_turn_off: true } => vec![Off, Low, Medium, High, Max],
            ClaudeThinking::Adaptive {
                can_turn_off: false,
            } => vec![Low, Medium, High, Max],
        },
        // `none` and `minimal` aren't confirmed per model by OpenAI's current pages, so
        // they aren't offered (see `policy::OPENAI_LOWEST_EFFORT`).
        ProviderKind::OpenAi if is_reasoning_model(&m) => vec![Low, Medium, High],
        ProviderKind::Gemini if is_reasoning_model(&m) => {
            let rest = m.strip_prefix("gemini-").unwrap_or(&m);
            if gemini_major(rest) >= 3 {
                if rest.starts_with("3-pro") {
                    vec![Low, High]
                } else if rest.starts_with("3.1-pro") {
                    vec![Low, Medium, High]
                } else if rest.contains("flash") && !rest.starts_with("3.8") {
                    vec![Minimal, Low, Medium, High]
                } else {
                    // `low` and `high` are in every Gemini 3 model's list.
                    vec![Low, High]
                }
            } else if rest.starts_with("2.5-pro") {
                vec![Low, Medium, High]
            } else {
                vec![Off, Low, Medium, High]
            }
        }
        _ => vec![],
    }
}

/// Whether a model with these levels still thinks at its lowest one: it lists levels but no `Off`.
pub fn thinking_always_on(levels: &[ThinkingLevel]) -> bool {
    !levels.is_empty() && !levels.contains(&ThinkingLevel::Off)
}

/// Whether a thinking model on this provider sends its reasoning as text, or only a token
/// count (the UI then says the reasoning isn't shown by this model):
/// - Anthropic: yes; Almend asks newer models for a summary (`display: "summarized"`),
///   since they leave it empty by default.
/// - Gemini: yes, thought summaries (`includeThoughts`).
/// - OpenAI: no, only `reasoning_tokens`. Its summaries need an opt-in some accounts
///   can't use, so Almend doesn't ask for them.
/// - OpenAI-compatible servers: whatever the server sends (`reasoning_content`), so not
///   known in advance: `None`.
pub fn sends_reasoning_text(kind: ProviderKind) -> Option<bool> {
    match kind {
        ProviderKind::Anthropic | ProviderKind::Gemini => Some(true),
        ProviderKind::OpenAi => Some(false),
        ProviderKind::OpenAiCompatible => None,
    }
}

/// The level chosen for this request, checked against the model's list. `None`: no
/// per-chat level, the caller policy (`ChatRequest::reasoning`) decides.
pub(crate) fn chosen(
    kind: ProviderKind,
    provider_id: &str,
    model_id: &str,
    req: &ChatRequest,
) -> Result<Option<ThinkingLevel>, CoreError> {
    let Some(level) = req.thinking else {
        return Ok(None);
    };
    let name = level_name(level);
    if !thinking_levels(kind, model_id).contains(&level) {
        return Err(unavailable(
            format!(
                "{model_id} can't think at the level \"{name}\". Choose another thinking level for this chat."
            ),
            format!("{provider_id}: thinking level {name} not accepted by {model_id}"),
            vec![],
        ));
    }
    Ok(Some(level))
}

/// The level as the vendors spell it (`low`, `medium`, ...).
pub(crate) fn level_name(level: ThinkingLevel) -> &'static str {
    match level {
        Off => "off",
        Minimal => "minimal",
        Low => "low",
        Medium => "medium",
        High => "high",
        Max => "max",
    }
}

pub(crate) fn gemini_major(rest: &str) -> u32 {
    rest.split(['-', '.'])
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn always_on_is_a_list_without_off() {
        let a = |id| thinking_always_on(&thinking_levels(ProviderKind::Anthropic, id));
        assert!(a("claude-sonnet-5-5"));
        assert!(!a("claude-opus-4-7"));
        assert!(thinking_always_on(&thinking_levels(
            ProviderKind::OpenAi,
            "gpt-5"
        )));
        assert!(!thinking_always_on(&thinking_levels(
            ProviderKind::OpenAiCompatible,
            "x"
        )));
    }

    #[test]
    fn levels_per_model() {
        let a = |id| thinking_levels(ProviderKind::Anthropic, id);
        assert_eq!(a("claude-sonnet-4-5"), vec![Off, Low, Medium, High]);
        assert_eq!(a("claude-opus-4-7"), vec![Off, Low, Medium, High, Max]);
        assert_eq!(a("claude-opus-5-5"), vec![Low, Medium, High, Max]);
        assert!(a("claude-3-5-haiku").is_empty());
        let o = |id| thinking_levels(ProviderKind::OpenAi, id);
        assert_eq!(o("gpt-5.1"), vec![Low, Medium, High]);
        assert_eq!(o("gpt-5-mini"), vec![Low, Medium, High]);
        assert_eq!(o("o3"), vec![Low, Medium, High]);
        assert!(o("gpt-4.1").is_empty());
        let g = |id| thinking_levels(ProviderKind::Gemini, id);
        assert_eq!(g("gemini-2.5-flash"), vec![Off, Low, Medium, High]);
        assert_eq!(g("models/gemini-2.5-pro"), vec![Low, Medium, High]);
        assert_eq!(g("gemini-3-pro-preview"), vec![Low, High]);
        assert_eq!(
            g("gemini-3-flash-preview"),
            vec![Minimal, Low, Medium, High]
        );
        assert!(g("gemini-2.0-flash").is_empty());
        assert!(thinking_levels(ProviderKind::OpenAiCompatible, "qwen3").is_empty());
    }
}
