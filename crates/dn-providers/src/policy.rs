//! Gateway policies shared by all providers.
//!
//! Reasoning: `Reasoning::Auto` turns thinking on only for callers that write prose the
//! user reads, and off whenever structured output is requested. Port of the earlier codebase's
//! caller-tagged policy (concept only, see the PR body for the source reference).

use dn_core::chat::{ChatRequest, Reasoning};

/// Callers whose output is prose for the user. Entries ending in `.*` match a prefix.
pub const DEFAULT_PROSE_CALLERS: &[&str] = &[
    "chat.reply",
    "chat.continue",
    "artifact.*",
    "document.*",
    "report.*",
    "twin.reply",
];

/// Callers that write long artifacts: they think, but at the lowest level, since reasoning
/// shares the output limit with the file. Entries ending in `.*` match a prefix.
pub const DEFAULT_LOW_CALLERS: &[&str] = &["artifact.*"];

/// How hard a request asks the model to think.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effort {
    Off,
    Low,
    Medium,
}

impl Effort {
    /// Whether the model thinks at all.
    pub fn on(self) -> bool {
        self != Effort::Off
    }
}

#[derive(Clone, Debug)]
pub struct ReasoningPolicy {
    pub prose_callers: Vec<String>,
    pub low_callers: Vec<String>,
}

impl Default for ReasoningPolicy {
    fn default() -> Self {
        Self {
            prose_callers: DEFAULT_PROSE_CALLERS
                .iter()
                .map(|s| s.to_string())
                .collect(),
            low_callers: DEFAULT_LOW_CALLERS.iter().map(|s| s.to_string()).collect(),
        }
    }
}

impl ReasoningPolicy {
    pub fn is_prose_caller(&self, caller: &str) -> bool {
        matches_caller(&self.prose_callers, caller)
    }

    /// How hard to think: off, the lowest level, or the usual one.
    pub fn effort(&self, req: &ChatRequest) -> Effort {
        if !self.thinking(req) {
            Effort::Off
        } else if self.low(req) {
            Effort::Low
        } else {
            Effort::Medium
        }
    }

    /// Whether a request that thinks should think at the lowest level: the request says so,
    /// or (with `Reasoning::Auto`) its caller writes long artifacts.
    pub fn low(&self, req: &ChatRequest) -> bool {
        self.thinking(req)
            && match req.reasoning {
                Reasoning::Low => true,
                Reasoning::Auto => matches_caller(&self.low_callers, &req.caller),
                Reasoning::On | Reasoning::Off => false,
            }
    }

    /// Whether to ask a reasoning-capable model to think for this request. Structured
    /// output (`response_schema`) always turns thinking off, even with `Reasoning::On`.
    pub fn thinking(&self, req: &ChatRequest) -> bool {
        if req.response_schema.is_some() {
            return false;
        }
        match req.reasoning {
            Reasoning::On | Reasoning::Low => true,
            Reasoning::Off => false,
            Reasoning::Auto => self.is_prose_caller(&req.caller),
        }
    }
}

fn matches_caller(list: &[String], caller: &str) -> bool {
    list.iter().any(|p| match p.strip_suffix(".*") {
        Some(prefix) => caller
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('.')),
        None => p == caller,
    })
}

/// The lowest `reasoning_effort` an OpenAI reasoning model accepts, for a request that
/// shouldn't think. Only models documented to take `none` get it (gpt-5.1, gpt-5.2,
/// gpt-6-luna, gpt-6.1-terra); the first gpt-5 models take `minimal` (not with web search);
/// every other one (o-series, gpt-5.4, most gpt-6) can't stop thinking and gets `low`.
pub fn openai_lowest_effort(model_id: &str, web_search: bool) -> &'static str {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    let is = |p: &str| m == p || m.strip_prefix(p).is_some_and(|r| r.starts_with('-'));
    if ["gpt-5.1", "gpt-5.2", "gpt-6-luna", "gpt-6.1-terra"]
        .iter()
        .any(|p| is(p))
    {
        "none"
    } else if ["gpt-5", "gpt-5-mini", "gpt-5-nano"].iter().any(|p| is(p)) && !web_search {
        "minimal"
    } else {
        "low"
    }
}

/// Best-effort guess from the model id; `probe_capabilities` refines it per provider.
pub fn is_reasoning_model(model_id: &str) -> bool {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    // OpenAI o-series and gpt-5 family.
    if m.starts_with("o1") || m.starts_with("o3") || m.starts_with("o4") || m.starts_with("gpt-5") {
        return true;
    }
    // Anthropic: 3.7 Sonnet and every 4+ generation model.
    if let Some(rest) = m.strip_prefix("claude-") {
        if rest.contains("3-7") {
            return true;
        }
        return rest
            .split('-')
            .filter_map(|p| p.parse::<u32>().ok())
            .next()
            .is_some_and(|major| major >= 4);
    }
    // Gemini 2.5+ thinks.
    if let Some(rest) = m.strip_prefix("gemini-") {
        let ver = rest.split('-').next().unwrap_or("");
        let mut it = ver.split('.');
        let major: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let minor: u32 = it.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        return major > 2 || (major == 2 && minor >= 5);
    }
    // Common open reasoning models behind OpenAI-compatible servers.
    ["deepseek-r1", "qwq", "qwen3", "gpt-oss", "magistral"]
        .iter()
        .any(|k| m.contains(k))
}

#[cfg(test)]
mod tests {
    #[test]
    fn openai_lowest_effort_only_sends_documented_values() {
        use super::openai_lowest_effort as l;
        assert_eq!(l("gpt-5.1", false), "none");
        assert_eq!(l("gpt-5.2-2025-12-11", false), "none");
        assert_eq!(l("openai/gpt-6-luna", false), "none");
        assert_eq!(l("gpt-5", false), "minimal");
        assert_eq!(l("gpt-5-mini-2025-08-07", false), "minimal");
        assert_eq!(l("gpt-5", true), "low");
        assert_eq!(l("gpt-5.4", false), "low");
        assert_eq!(l("gpt-5.1-codex", false), "none");
        assert_eq!(l("gpt-6-astra", false), "low");
        assert_eq!(l("o3", false), "low");
        assert_eq!(l("o4-mini", false), "low");
    }

    use super::*;
    use dn_core::model::ModelRef;

    fn req(caller: &str, reasoning: Reasoning, schema: bool) -> ChatRequest {
        ChatRequest {
            thinking: None,
            model: ModelRef::Local {
                model_id: "x".into(),
            },
            messages: vec![],
            tools: vec![],
            max_tokens: None,
            temperature: None,
            response_schema: schema.then(|| serde_json::json!({"type": "object"})),
            reasoning,
            caller: caller.into(),
            cache_prefix: None,
            adapter: None,
            native_web_search: None,
        }
    }

    #[test]
    fn auto_thinks_only_for_prose_callers_without_schema() {
        let p = ReasoningPolicy::default();
        assert!(p.thinking(&req("chat.reply", Reasoning::Auto, false)));
        assert!(p.thinking(&req("artifact.update", Reasoning::Auto, false)));
        assert!(!p.thinking(&req("artifact", Reasoning::Auto, false)));
        assert!(!p.thinking(&req("artifactx.y", Reasoning::Auto, false)));
        assert!(!p.thinking(&req("chat.title", Reasoning::Auto, false)));
        assert!(!p.thinking(&req("chat.reply", Reasoning::Auto, true)));
        assert!(p.thinking(&req("chat.title", Reasoning::On, false)));
        assert!(!p.thinking(&req("chat.title", Reasoning::On, true)));
        assert!(!p.thinking(&req("chat.reply", Reasoning::Off, false)));
    }

    #[test]
    fn reasoning_model_guess() {
        for m in [
            "o3-mini",
            "gpt-5-mini",
            "claude-sonnet-4-5",
            "claude-3-7-sonnet-latest",
            "claude-opus-5-5",
            "gemini-2.5-flash",
            "models/gemini-3-pro",
            "qwen3:8b",
        ] {
            assert!(is_reasoning_model(m), "{m}");
        }
        for m in [
            "gpt-4o",
            "claude-3-5-haiku-latest",
            "gemini-2.0-flash",
            "llama3.3:70b",
        ] {
            assert!(!is_reasoning_model(m), "{m}");
        }
    }

    #[test]
    fn artifact_callers_and_an_explicit_low_think_at_the_lowest_level() {
        let p = ReasoningPolicy::default();
        assert_eq!(
            p.effort(&req("chat.reply", Reasoning::Auto, false)),
            Effort::Medium
        );
        assert_eq!(
            p.effort(&req("artifact.update", Reasoning::Auto, false)),
            Effort::Low
        );
        assert_eq!(
            p.effort(&req("chat.reply", Reasoning::Low, false)),
            Effort::Low
        );
        assert_eq!(
            p.effort(&req("chat.reply", Reasoning::On, false)),
            Effort::Medium
        );
        // Structured output and Off never think, whatever the caller.
        assert_eq!(
            p.effort(&req("artifact.update", Reasoning::Auto, true)),
            Effort::Off
        );
        assert_eq!(
            p.effort(&req("chat.reply", Reasoning::Off, false)),
            Effort::Off
        );
        assert!(Effort::Low.on() && !Effort::Off.on());
    }
}
