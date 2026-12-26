//! Moonshot's Kimi API (platform.kimi.ai): OpenAI Chat Completions (`openai.rs`) with
//! Kimi's own request rules, from Moonshot's model overview and thinking guides:
//! - The K3 series always thinks; `reasoning_effort` (`low`, `high`, `max`) sets how much.
//!   `kimi-k3.2-flash` also takes `medium`. Almend always sends one, so Moonshot's default
//!   (`max`, its most expensive) never applies unasked.
//! - K2.5 and K2.6 think by default and turn it off with `thinking: {"type": "disabled"}`
//!   (their instant mode).
//! - K2.7 Code always thinks and takes no setting.
//! - Sampling settings are fixed per model and any other value is refused, so none is sent.
//! - A model that thinks needs its `reasoning_content` back on an assistant turn with tool
//!   calls. Whether a model thought is taken from what its stream returned, not its name
//!   (the list is open); the name table is only for the effort settings.

use crate::adapter::Inner;
use crate::thinking::level_name;
use dn_core::chat::{ChatMessage, ChatRequest, ThinkingLevel};
use serde_json::{Map, Value, json};

use ThinkingLevel::*;

/// The effort a K3 model is sent when the chat chose no level and the caller wants thinking.
const K3_DEFAULT: ThinkingLevel = High;
/// The effort a K3 model is sent when the caller wants little or no thinking: K3 can't turn
/// thinking off, so the lowest effort is the minimum.
const K3_MINIMUM: ThinkingLevel = Low;

fn bare(model_id: &str) -> String {
    let m = model_id.to_ascii_lowercase();
    m.rsplit('/').next().unwrap_or(&m).to_string()
}

fn k3(m: &str) -> bool {
    m.starts_with("kimi-k3")
}

/// K2.5 and K2.6: thinking that can be turned off.
fn switchable(m: &str) -> bool {
    m.starts_with("kimi-k2.5") || m.starts_with("kimi-k2.6")
}

/// The thinking levels Almend sends for a Kimi model, lowest first. K3 has no Off: it
/// always thinks. K2.7 Code, and models whose settings aren't known here, take none.
pub(crate) fn levels(model_id: &str) -> &'static [ThinkingLevel] {
    let m = bare(model_id);
    if m.starts_with("kimi-k3.2-flash") {
        &[Low, Medium, High, Max]
    } else if k3(&m) {
        &[Low, High, Max]
    } else if switchable(&m) {
        &[Off, High]
    } else {
        &[]
    }
}

/// Sets Kimi's thinking and limit fields on a Chat Completions body, and drops the sampling
/// settings it refuses.
pub(crate) fn apply(inner: &Inner, model: &str, req: &ChatRequest, o: &mut Map<String, Value>) {
    o.remove("temperature");
    if let Some(n) = o.remove("max_tokens") {
        o.insert("max_completion_tokens".into(), n);
    }
    let m = bare(model);
    let policy = &inner.cfg.reasoning;
    if k3(&m) {
        let level = req
            .thinking
            .unwrap_or(if !policy.thinking(req) || policy.low(req) {
                K3_MINIMUM
            } else {
                K3_DEFAULT
            });
        o.insert("reasoning_effort".into(), json!(level_name(level)));
        return;
    }
    if switchable(&m) {
        let on = match req.thinking {
            Some(l) => l != Off,
            None => policy.thinking(req),
        };
        o.insert(
            "thinking".into(),
            json!({"type": if on { "enabled" } else { "disabled" }}),
        );
    }
}

/// The level a Kimi body was sent with (`Usage::thinking`), read from the fields sent.
/// `None` when the body doesn't say.
pub(crate) fn sent(body: &Value) -> Option<ThinkingLevel> {
    if let Some(e) = body["reasoning_effort"].as_str() {
        return match e {
            "low" => Some(Low),
            "medium" => Some(Medium),
            "high" => Some(High),
            "max" => Some(Max),
            _ => None,
        };
    }
    match body["thinking"]["type"].as_str() {
        Some("enabled") => Some(High),
        Some("disabled") => Some(Off),
        _ => None,
    }
}

/// The `reasoning_content` to send back on an assistant message with tool calls: the turn's
/// own reasoning when this provider and model left it ([`ChatMessage::provider_state`],
/// made only when the stream returned reasoning). Otherwise an empty one: that state is
/// kept in memory only, so tool calls from an earlier chat turn (or from before a restart)
/// come back without it, and Moonshot refuses a thinking model's tool-call message that
/// has no `reasoning_content` field at all. Whether the model thinks isn't known from its
/// name for every listed model, so every tool-call message carries the field.
pub(crate) fn reasoning_of(inner: &Inner, model: &str, m: &ChatMessage) -> Option<Value> {
    if m.tool_calls.is_empty() {
        return None;
    }
    let text = m
        .provider_state
        .as_ref()
        .filter(|s| s.provider_id == inner.id() && s.model_id == model)
        .and_then(|s| s.data["reasoning_content"].as_str().map(str::to_string))
        .unwrap_or_default();
    Some(json!(text))
}
