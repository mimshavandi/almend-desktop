//! OpenTelemetry GenAI semantic-convention names for run traces (ADR-0020 §8).
//!
//! Spans and the stored run result use the names of the OpenTelemetry GenAI semantic
//! conventions (`open-telemetry/semantic-conventions-genai`, Development status, main at
//! `e684020`, 2026-12-11), so traces could be exported later. Nothing here exports: traces stay
//! on the device. Only names, ids and counts go in these fields, never prompt, message,
//! tool-argument or tool-result content.

use dn_core::chat::{FinishReason, Usage};
use dn_core::model::ModelRef;
use dn_core::run::RunResult;

pub const OPERATION_NAME: &str = "gen_ai.operation.name";
pub const PROVIDER_NAME: &str = "gen_ai.provider.name";
pub const REQUEST_MODEL: &str = "gen_ai.request.model";
pub const RESPONSE_FINISH_REASONS: &str = "gen_ai.response.finish_reasons";
pub const USAGE_INPUT_TOKENS: &str = "gen_ai.usage.input_tokens";
pub const USAGE_OUTPUT_TOKENS: &str = "gen_ai.usage.output_tokens";
pub const USAGE_CACHE_READ_INPUT_TOKENS: &str = "gen_ai.usage.cache_read.input_tokens";
pub const USAGE_CACHE_WRITE_INPUT_TOKENS: &str = "gen_ai.usage.cache_write.input_tokens";
pub const TOOL_NAME: &str = "gen_ai.tool.name";
pub const TOOL_CALL_ID: &str = "gen_ai.tool.call.id";
pub const ERROR_TYPE: &str = "error.type";

/// `gen_ai.operation.name` of a model call.
pub const OP_CHAT: &str = "chat";
/// `gen_ai.operation.name` of a tool call.
pub const OP_EXECUTE_TOOL: &str = "execute_tool";

/// `gen_ai.provider.name`: the spec's well-known value where it has one. A local model
/// and an OpenAI-compatible endpoint have none, so they get an `almend.` name.
pub fn provider_name(model: &ModelRef) -> String {
    match model {
        ModelRef::Local { .. } => "almend.local".to_owned(),
        ModelRef::Remote { .. } => "almend.remote".to_owned(),
        ModelRef::Byok { provider_id, .. } => match provider_id.as_str() {
            "gemini" => "gcp.gemini".to_owned(),
            "xai" => "x_ai".to_owned(),
            other => other.to_owned(),
        },
    }
}

/// `gen_ai.request.model`: the model id as the provider names it.
pub fn request_model(model: &ModelRef) -> &str {
    match model {
        ModelRef::Local { model_id }
        | ModelRef::Byok { model_id, .. }
        | ModelRef::Remote { model_id, .. } => model_id,
    }
}

/// One `gen_ai.response.finish_reasons` entry.
pub fn finish_reason(f: FinishReason) -> &'static str {
    match f {
        FinishReason::Stop => "stop",
        FinishReason::Length => "length",
        FinishReason::ToolCalls => "tool_calls",
        FinishReason::Cancelled => "cancelled",
        FinishReason::Error => "error",
    }
}

/// A trace field value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    Int(u64),
}

/// The usage counts under their GenAI names. Cache counts only when not zero, as the spec asks.
pub fn usage_fields(u: &Usage) -> Vec<(&'static str, Value)> {
    let mut out = vec![
        (USAGE_INPUT_TOKENS, Value::Int(u.input_tokens.into())),
        (USAGE_OUTPUT_TOKENS, Value::Int(u.output_tokens.into())),
    ];
    if u.cached_input_tokens > 0 {
        out.push((
            USAGE_CACHE_READ_INPUT_TOKENS,
            Value::Int(u.cached_input_tokens.into()),
        ));
    }
    if u.cache_write_tokens > 0 {
        out.push((
            USAGE_CACHE_WRITE_INPUT_TOKENS,
            Value::Int(u.cache_write_tokens.into()),
        ));
    }
    out
}

/// A stored run result under the GenAI names: provider, model and usage. Fields with no
/// GenAI name (steps, wall time, stop reason) keep ours.
pub fn run_result_fields(r: &RunResult) -> Vec<(&'static str, Value)> {
    let mut out = vec![
        (OPERATION_NAME, Value::Str(OP_CHAT.to_owned())),
        (PROVIDER_NAME, Value::Str(provider_name(&r.model))),
        (
            REQUEST_MODEL,
            Value::Str(request_model(&r.model).to_owned()),
        ),
    ];
    out.extend(usage_fields(&r.usage));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_use_the_well_known_values() {
        let m = |s: &str| s.parse::<ModelRef>().unwrap();
        assert_eq!(provider_name(&m("byok:gemini:gemini-3-pro")), "gcp.gemini");
        assert_eq!(
            provider_name(&m("byok:anthropic:claude-opus-5-5")),
            "anthropic"
        );
        assert_eq!(provider_name(&m("byok:openai:gpt-5")), "openai");
        assert_eq!(provider_name(&m("local:qwen3-8b")), "almend.local");
        assert_eq!(provider_name(&m("remote:box:llama")), "almend.remote");
        assert_eq!(request_model(&m("byok:openai:gpt-5")), "gpt-5");
    }

    #[test]
    fn cache_counts_only_when_present() {
        let u = Usage {
            input_tokens: 10,
            output_tokens: 3,
            cached_input_tokens: 4,
            ..Usage::default()
        };
        assert_eq!(
            usage_fields(&u),
            vec![
                (USAGE_INPUT_TOKENS, Value::Int(10)),
                (USAGE_OUTPUT_TOKENS, Value::Int(3)),
                (USAGE_CACHE_READ_INPUT_TOKENS, Value::Int(4)),
            ]
        );
    }
}
