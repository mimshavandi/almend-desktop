//! Matching the host's models to a manifest's capabilities (OML §3.3, §3.5).
//!
//! - A model is offered for a capability only if it serves the capability's type and meets
//!   every constraint.
//! - A constraint this host doesn't understand is never met: the capability then matches no
//!   model, and [`MatchGap::NotUnderstood`] lists it for the approval screen.
//! - `allow_remote` absent or `false`: only models on this computer.
//! - A model whose fit is `too_large` is never offered.
//!
//! Fit comes from a [`FitEstimator`]; [`ModelsFit`] is the one backed by `dn-models`' fit
//! estimator, so an app sees the numbers the person sees in the catalogue (ADR-0030 §1).

use crate::manifest::{Capability, CapabilityType, ValidManifest};
use dn_core::model::FitStatus;
use dn_models::{Machine, ModelFootprint};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Where a model runs (OML §4.2 `runs_on`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunsOn {
    ThisComputer,
    Elsewhere,
}

/// One model the host has, as matching sees it. `None` and empty lists mean "not known",
/// and a constraint on something not known is not met.
#[derive(Clone, Debug, PartialEq)]
pub struct HostModel {
    pub id: String,
    pub name: String,
    /// The capability types it can serve.
    pub serves: Vec<CapabilityType>,
    pub runs_on: RunsOn,
    pub loaded: bool,
    /// BCP 47 tags of the languages it handles.
    pub languages: Option<Vec<String>>,
    pub context_tokens: Option<u64>,
    pub tool_calls: bool,
    pub json_output: bool,
    pub image_input_formats: Vec<String>,
    /// Embeddings: the vector size.
    pub embedding_dimensions: Option<u64>,
    /// Embeddings: the longest input, in tokens.
    pub max_input_tokens: Option<u64>,
}

/// OML fit rating (OML §3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FitRating {
    Good,
    Tight,
    TooLarge,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Speed {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tokens_per_second: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub realtime_factor: Option<f64>,
}

/// A model's fit on this machine, in the shape of OML §3.5.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fit {
    pub rating: FitRating,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_required_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_available_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// Set only with `speed`: whether it was measured on this machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measured: Option<bool>,
}

impl Fit {
    pub fn unknown() -> Self {
        Self {
            rating: FitRating::Unknown,
            memory_required_bytes: None,
            memory_available_bytes: None,
            speed: None,
            measured: None,
        }
    }
}

/// Where fit comes from. A trait so tests can stub it.
pub trait FitEstimator {
    fn fit(&self, model: &HostModel) -> Fit;
}

/// Fit from `dn-models`' estimator: a model with a known GGUF footprint gets its rating and
/// memory figures at the recommended settings; any other model is `unknown`. No speed: the
/// estimator has no measured or estimated speed to give.
pub struct ModelsFit {
    pub machine: Machine,
    /// GGUF footprints by model id.
    pub footprints: HashMap<String, ModelFootprint>,
}

impl FitEstimator for ModelsFit {
    fn fit(&self, model: &HostModel) -> Fit {
        let Some(fp) = self.footprints.get(&model.id) else {
            return Fit::unknown();
        };
        let report = dn_models::fit(fp, &self.machine);
        Fit {
            rating: rating_of(report.status),
            memory_required_bytes: Some(report.recommended.need_bytes),
            memory_available_bytes: Some(report.recommended.budget_bytes),
            speed: None,
            measured: None,
        }
    }
}

/// `dn-models`' statuses in OML terms. `MemoryPressure` still loads, using most of the
/// memory, so it is `tight`; only `MemoryBlocked` won't run.
pub fn rating_of(s: FitStatus) -> FitRating {
    match s {
        FitStatus::Ready => FitRating::Good,
        FitStatus::Caution | FitStatus::MemoryPressure => FitRating::Tight,
        FitStatus::MemoryBlocked => FitRating::TooLarge,
    }
}

/// A model offered for a capability.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchedModel {
    pub id: String,
    pub runs_on: RunsOn,
    pub fit: Fit,
}

/// Why a capability can't be matched to any model, whatever the host has.
#[derive(Clone, Debug, PartialEq)]
pub enum MatchGap {
    /// Of a type this host doesn't know; left out (OML §3.2).
    UnknownType,
    /// These constraints aren't understood by this host, so none is met (OML §3.3).
    NotUnderstood(Vec<String>),
    /// `long-render` runs work as jobs, which wait for the inference queue (ADR-0032).
    NeedsJobs,
}

/// The models that can serve one capability of the manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct CapabilityMatch {
    pub id: String,
    pub kind: String,
    pub required: bool,
    pub models: Vec<MatchedModel>,
    pub gap: Option<MatchGap>,
}

/// For each capability of `manifest`, in order, the models of `models` that may be offered.
pub fn match_manifest(
    manifest: &ValidManifest,
    models: &[HostModel],
    fit: &dyn FitEstimator,
) -> Vec<CapabilityMatch> {
    manifest
        .manifest()
        .capabilities
        .iter()
        .map(|c| match_capability(c, models, fit))
        .collect()
}

fn match_capability(
    c: &Capability,
    models: &[HostModel],
    fit: &dyn FitEstimator,
) -> CapabilityMatch {
    let mut out = CapabilityMatch {
        id: c.id.clone(),
        kind: c.kind.clone(),
        required: c.required,
        models: vec![],
        gap: None,
    };
    let Some(t) = c.known_type() else {
        out.gap = Some(MatchGap::UnknownType);
        return out;
    };
    if t == CapabilityType::LongRender {
        out.gap = Some(MatchGap::NeedsJobs);
        return out;
    }
    let not_understood: Vec<String> = c
        .constraints
        .keys()
        .filter(|k| !understood(t, k))
        .cloned()
        .collect();
    if !not_understood.is_empty() {
        out.gap = Some(MatchGap::NotUnderstood(not_understood));
        return out;
    }
    for m in models {
        if !m.serves.contains(&t) || !meets(t, &c.constraints, m) {
            continue;
        }
        let f = fit.fit(m);
        if f.rating == FitRating::TooLarge {
            continue;
        }
        out.models.push(MatchedModel {
            id: m.id.clone(),
            runs_on: m.runs_on,
            fit: f,
        });
    }
    out
}

/// The constraints this host can check for a type. Others in the specification (audio,
/// image, music) need model details the host doesn't describe yet, so they are not
/// understood, and never met.
fn understood(t: CapabilityType, key: &str) -> bool {
    use CapabilityType::*;
    match key {
        "languages" | "allow_remote" => true,
        "min_context_tokens" | "tool_calls" | "json_output" | "image_input_formats" => {
            matches!(t, Chat | Vision)
        }
        "dimensions" | "min_input_tokens" => t == Embeddings,
        _ => false,
    }
}

/// Whether `m` meets every constraint (all of them understood, see [`understood`]).
fn meets(t: CapabilityType, constraints: &Map<String, Value>, m: &HostModel) -> bool {
    let remote_ok = constraints
        .get("allow_remote")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if m.runs_on == RunsOn::Elsewhere && !remote_ok {
        return false;
    }
    constraints.iter().all(|(k, v)| match k.as_str() {
        "allow_remote" => true,
        "languages" => strings(v).iter().all(|want| speaks(m, want)),
        "min_context_tokens" => at_least(m.context_tokens, v),
        "tool_calls" => !v.as_bool().unwrap_or(true) || m.tool_calls,
        "json_output" => !v.as_bool().unwrap_or(true) || m.json_output,
        "image_input_formats" => strings(v).iter().all(|f| {
            m.image_input_formats
                .iter()
                .any(|h| h.eq_ignore_ascii_case(f))
        }),
        "dimensions" => integer(v).is_some_and(|d| m.embedding_dimensions == Some(d)),
        "min_input_tokens" => at_least(m.max_input_tokens, v),
        _ => {
            debug_assert!(!understood(t, k));
            false
        }
    })
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn at_least(have: Option<u64>, want: &Value) -> bool {
    matches!((have, integer(want)), (Some(h), Some(w)) if h >= w)
}

/// A non-negative integer, also when written as an integral float (`512.0`): JSON doesn't
/// tell the two apart, and I-JSON parsing already refused any beyond 2^53 − 1.
fn integer(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 9_007_199_254_740_992.0)
            .map(|f| f as u64)
    })
}

/// A model handles `want` if it lists the same tag, or a shorter tag that `want` extends
/// (a model listing `en` handles `en-GB`). Case-insensitive, as BCP 47 is.
fn speaks(m: &HostModel, want: &str) -> bool {
    let want = want.to_ascii_lowercase();
    m.languages.iter().flatten().any(|have| {
        let have = have.to_ascii_lowercase();
        want == have || (want.starts_with(&have) && want.as_bytes().get(have.len()) == Some(&b'-'))
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::manifest::parse_manifest;
    use crate::manifest::tests::pocket_notes;
    use serde_json::json;

    /// Fit by model id; anything else is `good`.
    pub(crate) struct StubFit(pub HashMap<&'static str, FitRating>);

    impl FitEstimator for StubFit {
        fn fit(&self, m: &HostModel) -> Fit {
            Fit {
                rating: *self.0.get(m.id.as_str()).unwrap_or(&FitRating::Good),
                memory_required_bytes: Some(1_000),
                memory_available_bytes: Some(8_000),
                speed: None,
                measured: None,
            }
        }
    }

    pub(crate) fn chat_model(id: &str) -> HostModel {
        HostModel {
            id: id.into(),
            name: id.to_uppercase(),
            serves: vec![CapabilityType::Chat],
            runs_on: RunsOn::ThisComputer,
            loaded: false,
            languages: Some(vec!["en".into(), "de".into()]),
            context_tokens: Some(32_768),
            tool_calls: true,
            json_output: true,
            image_input_formats: vec![],
            embedding_dimensions: None,
            max_input_tokens: None,
        }
    }

    pub(crate) fn embed_model(id: &str) -> HostModel {
        HostModel {
            serves: vec![CapabilityType::Embeddings],
            languages: None,
            context_tokens: None,
            tool_calls: false,
            json_output: false,
            embedding_dimensions: Some(768),
            max_input_tokens: Some(8_192),
            ..chat_model(id)
        }
    }

    fn ids(m: &CapabilityMatch) -> Vec<&str> {
        m.models.iter().map(|x| x.id.as_str()).collect()
    }

    fn run(manifest: &Value, models: &[HostModel], fit: &StubFit) -> Vec<CapabilityMatch> {
        let m = parse_manifest(manifest.to_string().as_bytes()).unwrap();
        match_manifest(&m, models, fit)
    }

    fn good() -> StubFit {
        StubFit(HashMap::new())
    }

    #[test]
    fn pocket_notes_matches_by_type_and_constraints() {
        let mut short = chat_model("short");
        short.context_tokens = Some(8_192);
        let mut french = chat_model("french");
        french.languages = Some(vec!["fr".into()]);
        let mut unknown_ctx = chat_model("unknown-ctx");
        unknown_ctx.context_tokens = None;
        let mut small_embed = embed_model("small-embed");
        small_embed.max_input_tokens = Some(256);
        let models = [
            chat_model("llama"),
            short,
            french,
            unknown_ctx,
            embed_model("nomic"),
            small_embed,
        ];
        let got = run(&pocket_notes(), &models, &good());
        assert_eq!(ids(&got[0]), ["llama"]);
        assert_eq!(got[0].gap, None);
        assert_eq!(ids(&got[1]), ["nomic"]);
        assert_eq!(got[2].models, vec![]);
        assert_eq!(got[2].gap, Some(MatchGap::NeedsJobs));
        assert_eq!(got[0].models[0].fit.rating, FitRating::Good);
    }

    #[test]
    fn too_large_is_never_offered_but_tight_and_unknown_are() {
        let models = [
            chat_model("a"),
            chat_model("b"),
            chat_model("c"),
            chat_model("d"),
        ];
        let fit = StubFit(HashMap::from([
            ("a", FitRating::TooLarge),
            ("b", FitRating::Tight),
            ("c", FitRating::Unknown),
        ]));
        let got = run(&pocket_notes(), &models, &fit);
        assert_eq!(ids(&got[0]), ["b", "c", "d"]);
    }

    #[test]
    fn remote_models_need_allow_remote() {
        let mut cloud = chat_model("cloud");
        cloud.runs_on = RunsOn::Elsewhere;
        let models = [chat_model("local"), cloud];
        assert_eq!(ids(&run(&pocket_notes(), &models, &good())[0]), ["local"]);

        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["allow_remote"] = json!(false);
        assert_eq!(ids(&run(&v, &models, &good())[0]), ["local"]);

        v["capabilities"][0]["constraints"]["allow_remote"] = json!(true);
        let got = run(&v, &models, &good());
        assert_eq!(ids(&got[0]), ["local", "cloud"]);
        assert_eq!(got[0].models[1].runs_on, RunsOn::Elsewhere);
    }

    #[test]
    fn unknown_constraints_match_nothing() {
        let mut v = pocket_notes();
        v["capabilities"][0]["constraints"]["reasoning_effort"] = json!("high");
        let got = run(&v, &[chat_model("llama")], &good());
        assert_eq!(got[0].models, vec![]);
        assert_eq!(
            got[0].gap,
            Some(MatchGap::NotUnderstood(vec!["reasoning_effort".into()]))
        );
        // A constraint of another type is not understood here either.
        let mut v = pocket_notes();
        v["capabilities"][1]["constraints"]["min_context_tokens"] = json!(10);
        let got = run(&v, &[embed_model("nomic")], &good());
        assert!(matches!(got[1].gap, Some(MatchGap::NotUnderstood(_))));
    }

    #[test]
    fn spec_constraints_the_host_cannot_check_are_not_understood() {
        let v = json!({"oml": "0.1", "app": {"name": "Voices"}, "purpose": "Speaks.",
            "capabilities": [{"id": "narrator", "type": "text-to-speech", "purpose": "Reads.",
                              "constraints": {"streaming": true}}]});
        let mut tts = chat_model("kokoro");
        tts.serves = vec![CapabilityType::TextToSpeech];
        let got = run(&v, &[tts], &good());
        assert_eq!(got[0].models, vec![]);
        assert_eq!(
            got[0].gap,
            Some(MatchGap::NotUnderstood(vec!["streaming".into()]))
        );
    }

    #[test]
    fn unknown_types_match_nothing() {
        let mut v = pocket_notes();
        v["capabilities"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "dance", "type": "choreography", "purpose": "Dances."}));
        let got = run(&v, &[chat_model("llama")], &good());
        assert_eq!(got[3].gap, Some(MatchGap::UnknownType));
        assert_eq!(got[3].models, vec![]);
    }

    #[test]
    fn boolean_dimension_language_and_format_constraints() {
        let base = json!({"oml": "0.1", "app": {"name": "A"}, "purpose": "P.",
            "capabilities": [{"id": "c", "type": "chat", "purpose": "P.", "constraints": {}}]});
        let with = |c: Value| {
            let mut v = base.clone();
            v["capabilities"][0]["constraints"] = c;
            v
        };
        let mut plain = chat_model("plain");
        plain.tool_calls = false;
        plain.json_output = false;
        plain.languages = Some(vec!["EN".into()]);
        let models = [chat_model("full"), plain];
        let m = |c| ids(&run(&with(c), &models, &good())[0]).join(",");
        assert_eq!(m(json!({"tool_calls": true})), "full");
        assert_eq!(m(json!({"tool_calls": false})), "full,plain");
        assert_eq!(m(json!({"json_output": true})), "full");
        assert_eq!(m(json!({"languages": ["en-GB"]})), "full,plain");
        assert_eq!(m(json!({"languages": ["de"]})), "full");
        assert_eq!(m(json!({"languages": ["fr"]})), "");
        assert_eq!(m(json!({"image_input_formats": ["image/png"]})), "");

        let embed = json!({"oml": "0.1", "app": {"name": "A"}, "purpose": "P.",
            "capabilities": [{"id": "e", "type": "embeddings", "purpose": "P.",
                              "constraints": {"dimensions": 768}}]});
        assert_eq!(ids(&run(&embed, &[embed_model("e")], &good())[0]), ["e"]);
        // Integral floats count as the integers they are.
        let float_embed = embed.to_string().replace("768", "768.0");
        let m = parse_manifest(float_embed.as_bytes()).unwrap();
        assert_eq!(
            ids(&match_manifest(&m, &[embed_model("e")], &good())[0]),
            ["e"]
        );
        let float_ctx = json!({"oml": "0.1", "app": {"name": "A"}, "purpose": "P.",
            "capabilities": [{"id": "c", "type": "chat", "purpose": "P.",
                              "constraints": {"min_context_tokens": 1}}]})
        .to_string()
        .replace(":1}", ":32768.0}");
        let m = parse_manifest(float_ctx.as_bytes()).unwrap();
        assert_eq!(
            ids(&match_manifest(&m, &models, &good())[0]),
            ["full", "plain"]
        );
        let mut other = embed.clone();
        other["capabilities"][0]["constraints"]["dimensions"] = json!(1024);
        assert!(
            run(&other, &[embed_model("e")], &good())[0]
                .models
                .is_empty()
        );
        // A model whose languages aren't known doesn't meet a language constraint.
        other["capabilities"][0]["constraints"] = json!({"languages": ["en"]});
        assert!(
            run(&other, &[embed_model("e")], &good())[0]
                .models
                .is_empty()
        );
    }

    #[test]
    fn models_fit_uses_the_dn_models_estimator() {
        let fp = ModelFootprint {
            weight_bytes: 4_920_000_000,
            expert_bytes: 0,
            expert_count: 0,
            expert_used: 0,
            n_params: 8_030_000_000,
            n_layer: 32,
            n_ctx_train: 131_072,
            n_vocab: 128_256,
            n_embd: 4096,
            kv_elems_per_token: 32 * 8 * (128 + 128),
            swa_kv_elems_per_token: 0,
            sliding_window: 0,
            quant: Some("Q4_K_M".into()),
            embedding: false,
        };
        const GIB: u64 = 1 << 30;
        let est = |ram| ModelsFit {
            machine: Machine::unified(ram),
            footprints: HashMap::from([("llama".to_string(), fp.clone())]),
        };
        let big = est(64 * GIB).fit(&chat_model("llama"));
        assert_eq!(big.rating, FitRating::Good);
        assert!(big.memory_required_bytes.unwrap() > 4_920_000_000);
        assert!(big.memory_available_bytes.is_some());
        assert_eq!(
            est(4 * GIB).fit(&chat_model("llama")).rating,
            FitRating::TooLarge
        );
        assert_eq!(est(64 * GIB).fit(&chat_model("other")), Fit::unknown());
        assert_eq!(rating_of(FitStatus::MemoryPressure), FitRating::Tight);
    }
}
