//! The thinking levels each hosted model really accepts, for the per-chat thinking level
//! (`ChatRequest::thinking`). Anthropic's and Google's lists follow their per-model tables;
//! OpenAI publishes none for every model, so its lists keep to the efforts its reasoning
//! guide documents. A level not in a model's list is refused before anything is sent,
//! never changed quietly.

use crate::adapter::ProviderKind;
use crate::anthropic::{ClaudeThinking, claude_thinking};
use crate::http::unavailable;
use crate::policy::is_reasoning_model;
use dn_core::CoreError;
use dn_core::chat::{ChatRequest, ThinkingLevel};
use serde_json::Value;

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
        ProviderKind::OpenAi => openai_efforts(&m).to_vec(),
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
        ProviderKind::Moonshot => crate::moonshot::levels(&m).to_vec(),
        _ => vec![],
    }
}

fn named(s: &str) -> Option<ThinkingLevel> {
    Some(match s {
        "minimal" => Minimal,
        "low" => Low,
        "medium" => Medium,
        "high" => High,
        "max" => Max,
        _ => return None,
    })
}

/// The level an Anthropic request body was sent with (`Usage.thinking`). Adaptive thinking
/// without an effort runs at Anthropic's default, high; a budget without a chosen level is
/// the configured budget, medium.
pub(crate) fn anthropic_sent(
    model: &str,
    body: &Value,
    chosen: Option<ThinkingLevel>,
) -> Option<ThinkingLevel> {
    if claude_thinking(model) == ClaudeThinking::None {
        return None;
    }
    match body["thinking"]["type"].as_str() {
        None | Some("disabled") => Some(Off),
        Some("enabled") => Some(chosen.unwrap_or(Medium)),
        Some(_) => match body["output_config"]["effort"].as_str() {
            None => Some(High),
            Some(e) => named(e),
        },
    }
}

/// The level an OpenAI Responses body was sent with.
pub(crate) fn responses_sent(body: &Value) -> Option<ThinkingLevel> {
    body["reasoning"]["effort"].as_str().and_then(named)
}

/// The level a Gemini body was sent with. Gemini 3 without a level runs at its default,
/// high; 2.5 budgets map back to the levels they were sent for (128 is 2.5 Pro's lowest).
pub(crate) fn gemini_sent(model: &str, body: &Value) -> Option<ThinkingLevel> {
    if thinking_levels(ProviderKind::Gemini, model).is_empty() {
        return None;
    }
    let c = &body["generationConfig"]["thinkingConfig"];
    if let Some(l) = c["thinkingLevel"].as_str() {
        return named(l);
    }
    match c["thinkingBudget"].as_i64() {
        None if c["includeThoughts"] == true => Some(High),
        None => None,
        Some(0) => Some(Off),
        Some(-1) => Some(Medium),
        Some(n) if n <= 1024 => Some(Low),
        Some(_) => Some(High),
    }
}

/// The reasoning efforts an OpenAI model takes, lowest first. o1-mini, o1-preview and the
/// gpt-5 chat models take none; gpt-5-pro takes only high.
pub(crate) fn openai_efforts(model_id: &str) -> &'static [ThinkingLevel] {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    if !crate::policy::openai_reasoning(m)
        || m.starts_with("o1-mini")
        || m.starts_with("o1-preview")
        || m.starts_with("gpt-5-chat")
    {
        &[]
    } else if m.starts_with("gpt-5-pro") {
        &[High]
    } else if m == crate::policy::GPT_6_3_ASTRA {
        // Its page also lists `xhigh`, which has no level here.
        &[Low, Medium, High, Max]
    } else {
        &[Low, Medium, High]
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
/// - Moonshot: yes, `reasoning_content`.
/// - OpenAI-compatible servers: whatever the server sends (`reasoning_content`), so not
///   known in advance: `None`.
pub fn sends_reasoning_text(kind: ProviderKind) -> Option<bool> {
    match kind {
        ProviderKind::Anthropic | ProviderKind::Gemini | ProviderKind::Moonshot => Some(true),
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
    let levels = thinking_levels(kind, model_id);
    if !levels.contains(&level) {
        let message = if levels.is_empty() {
            format!(
                "{model_id} has no thinking control, so it can't take the level \"{name}\". \
                 Turn the thinking level off for this chat (Auto)."
            )
        } else {
            let names: Vec<&str> = levels.iter().map(|&l| level_name(l)).collect();
            format!(
                "{model_id} can't think at the level \"{name}\"; it takes {}. Choose one of \
                 those for this chat.",
                names.join(", ")
            )
        };
        return Err(unavailable(
            message,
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

    /// #2102: OpenAI's page for gpt-6.3-astra lists low to max (and xhigh, which has no
    /// level here); it is a reasoning model that takes pictures.
    #[test]
    fn gpt_6_3_astra_follows_its_page() {
        assert_eq!(openai_efforts("gpt-6.3-astra"), [Low, Medium, High, Max]);
        assert!(crate::policy::openai_reasoning("gpt-6.3-astra"));
        let caps = crate::adapter::guess_caps(ProviderKind::OpenAi, "gpt-6.3-astra", None);
        assert!(caps.vision && caps.reasoning && caps.tools);
    }

    /// #2103: what the generated model data says wins over the name; the name is used only for
    /// a model the data doesn't list.
    #[test]
    fn openai_reasoning_and_pictures_come_from_the_model_data() {
        use crate::adapter::guess_caps;
        // Listed, with no name prefix that says so.
        let sol = guess_caps(ProviderKind::OpenAi, "gpt-6.2-sol", None);
        assert!(sol.reasoning && sol.vision);
        assert_eq!(openai_efforts("gpt-6.2-sol"), [Low, Medium, High]);
        // Listed as not reading pictures, though the name would say it does.
        assert!(!guess_caps(ProviderKind::OpenAi, "gpt-6.2-cyber", None).vision);
        assert!(!guess_caps(ProviderKind::OpenAi, "o3-mini", None).vision);
        // Listed as not reasoning.
        assert!(!guess_caps(ProviderKind::OpenAi, "gpt-4o", None).reasoning);
        // Not listed: the name decides.
        assert!(guess_caps(ProviderKind::OpenAi, "gpt-5-unlisted", None).reasoning);
        assert!(!guess_caps(ProviderKind::OpenAi, "gpt-9-unlisted", None).reasoning);
        // Another provider's models aren't looked up in OpenAI's data.
        assert!(!guess_caps(ProviderKind::OpenAiCompatible, "gpt-6.2-sol", None).reasoning);
    }

    #[test]
    fn the_level_sent_is_read_back_from_the_body() {
        use serde_json::json;
        let a = |m, b| anthropic_sent(m, &b, None);
        assert_eq!(a("claude-3-5-haiku", json!({})), None);
        assert_eq!(a("claude-sonnet-4-5", json!({})), Some(Off));
        assert_eq!(
            a(
                "claude-sonnet-4-5",
                json!({"thinking": {"type": "enabled"}})
            ),
            Some(Medium)
        );
        assert_eq!(
            a("claude-opus-4-7", json!({"thinking": {"type": "disabled"}})),
            Some(Off)
        );
        assert_eq!(
            a(
                "claude-sonnet-5-5",
                json!({"thinking": {"type": "adaptive"}})
            ),
            Some(High)
        );
        assert_eq!(
            a(
                "claude-sonnet-5-5",
                json!({"thinking": {"type": "adaptive"}, "output_config": {"effort": "low"}})
            ),
            Some(Low)
        );
        assert_eq!(
            responses_sent(&json!({"reasoning": {"effort": "low"}})),
            Some(Low)
        );
        assert_eq!(responses_sent(&json!({})), None);
        let g = |m, c| gemini_sent(m, &json!({"generationConfig": {"thinkingConfig": c}}));
        assert_eq!(
            g(
                "gemini-3-flash-preview",
                json!({"thinkingLevel": "minimal"})
            ),
            Some(Minimal)
        );
        assert_eq!(
            g("gemini-3-pro-preview", json!({"includeThoughts": true})),
            Some(High)
        );
        assert_eq!(
            g("gemini-2.5-flash", json!({"thinkingBudget": 0})),
            Some(Off)
        );
        assert_eq!(
            g("gemini-2.5-pro", json!({"thinkingBudget": 128})),
            Some(Low)
        );
        assert_eq!(
            g(
                "gemini-2.5-flash",
                json!({"includeThoughts": true, "thinkingBudget": -1})
            ),
            Some(Medium)
        );
        assert_eq!(
            g(
                "gemini-2.5-pro",
                json!({"includeThoughts": true, "thinkingBudget": 32768})
            ),
            Some(High)
        );
        assert_eq!(g("gemini-1.5-pro", json!({})), None);
    }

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
