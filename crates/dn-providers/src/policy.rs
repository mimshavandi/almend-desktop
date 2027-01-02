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
];

/// Prose callers added at start-up by code outside this repository (a private add-on's own
/// caller tags), on top of [`DEFAULT_PROSE_CALLERS`].
static REGISTERED_PROSE_CALLERS: std::sync::RwLock<Vec<String>> =
    std::sync::RwLock::new(Vec::new());

/// Adds callers whose output is prose for the user, for every [`ReasoningPolicy`] made after
/// this. Entries ending in `.*` match a prefix. Call it once at start-up, before any provider
/// is built.
pub fn register_prose_callers<I, S>(callers: I)
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut registered = REGISTERED_PROSE_CALLERS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for c in callers {
        let c = c.into();
        if !registered.contains(&c) {
            registered.push(c);
        }
    }
}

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
                .chain(
                    REGISTERED_PROSE_CALLERS
                        .read()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .iter()
                        .cloned(),
                )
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

/// The `reasoning_effort` an OpenAI reasoning model gets for a request that shouldn't
/// think. `none` and `minimal` are taken only by some models, and OpenAI's current pages
/// don't confirm which ones for the models offered here; every reasoning model takes
/// `low`, so that is sent.
pub const OPENAI_LOWEST_EFFORT: &str = "low";

/// OpenAI's page for it (developers.openai.com/api/docs/models/gpt-6.3-astra): a
/// reasoning model with image input and efforts low to max (#2102).
pub(crate) const GPT_6_3_ASTRA: &str = "gpt-6.3-astra";

/// Best-effort guess from the model id; `probe_capabilities` refines it per provider.
pub fn is_reasoning_model(model_id: &str) -> bool {
    let m = model_id.to_ascii_lowercase();
    let m = m.rsplit('/').next().unwrap_or(&m);
    // OpenAI o-series and gpt-5 family.
    if m.starts_with("o1")
        || m.starts_with("o3")
        || m.starts_with("o4")
        || m.starts_with("gpt-5")
        || m == GPT_6_3_ASTRA
    {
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

    use super::*;
    use dn_core::model::ModelRef;

    #[test]
    fn callers_registered_at_start_up_are_prose_for_policies_made_after() {
        assert!(!ReasoningPolicy::default().is_prose_caller("addon-registry-test.reply"));
        register_prose_callers(["addon-registry-test.reply", "addon-registry-test.reply"]);
        let p = ReasoningPolicy::default();
        assert!(p.is_prose_caller("addon-registry-test.reply"));
        assert!(p.is_prose_caller("chat.reply"));
        assert_eq!(
            p.prose_callers
                .iter()
                .filter(|c| *c == "addon-registry-test.reply")
                .count(),
            1
        );
    }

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
