//! `dn eval cache` (#511, ADR-0020 §6): how much of each turn's prompt a provider reads
//! from its cache, through the app's own path (the chat policy and the context assembler,
//! whose stable prefix becomes the cache breakpoints).
//!
//! A synthetic chat: a long stable system prompt and project knowledge (several thousand
//! tokens, generated here), then `--turns` short questions, each answered by the model and
//! kept for the next turn. Per turn the report gives the input tokens, the tokens read from
//! the cache and written to it, and the input cost relative to no caching, with Anthropic's
//! published multipliers (cache reads 0.1, cache writes 1.25 of the input price).
//!
//! On Anthropic it sends the chat with your key, only when you run it. With `--provider
//! local` it runs a local model, whose own prompt cache reports what it reused; nothing is
//! sent.

use super::{Report, eval_config};
use clap::Args;
use dn_agent::{CancelToken, NoTools, run_loop_with};
use dn_core::chat::{ChatMessage, Role, Usage};
use dn_core::model::ModelRef;
use dn_core::untrusted::SourceRef;
use dn_providers::{ProviderConfig, ProviderKind};
use dn_runtime::{Estimator, Item, Parts, Policy, TurnBuilder};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Arc;

const QUESTIONS: &[&str] = &[
    "Summarise the launch plan in two sentences.",
    "Which risks does the plan name?",
    "Who owns the pricing decision?",
    "What happens in week three?",
    "What should I do first tomorrow?",
    "List the open questions.",
];

#[derive(Args)]
pub struct CacheArgs {
    /// The Anthropic model id (e.g. claude-sonnet-5-5), or with `--provider local` a GGUF
    /// path or downloaded catalogue id.
    #[command(flatten)]
    model: super::ModelArgs,
    /// Where it runs: Anthropic (sends the chat with your key), or a local model (its own
    /// prompt cache; nothing is sent).
    #[arg(long, value_enum, default_value_t = Provider::Anthropic)]
    provider: Provider,
    /// The environment variable holding the Anthropic key.
    #[arg(long, default_value = "ANTHROPIC_API_KEY")]
    anthropic_key_env: String,
    /// Turns to run (at most 6).
    #[arg(long, default_value_t = 4)]
    turns: usize,
    /// Report path (default `eval-cache-<unix time>.json`).
    #[arg(long)]
    out: Option<PathBuf>,
    /// A core profile in the prompt (#346): `frozen` keeps it the same on every turn, as the
    /// app does; `changing` adds a memory each turn, as a profile rebuilt every turn would.
    #[arg(long, value_enum, default_value_t = ProfileMode::None)]
    profile: ProfileMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
enum Provider {
    Anthropic,
    Local,
}

/// The local context the chat is read at.
const LOCAL_CTX: u32 = 16_384;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProfileMode {
    None,
    Frozen,
    Changing,
}

/// The profile for turn `i` (0-based).
fn profile_text(mode: ProfileMode, i: usize) -> Option<String> {
    let items = [
        "(preference, answers) Prefers short answers.",
        "(style, tone) Likes a friendly, direct tone.",
        "(person, Mira) Mira owns pricing.",
        "(project, launch) The launch is in May.",
        "(fact, team) The team has five people.",
        "(commitment, review) Reviews the plan every Monday.",
        "(preference, format) Likes bullet points for lists.",
    ];
    let n = match mode {
        ProfileMode::None => return None,
        ProfileMode::Frozen => 3,
        ProfileMode::Changing => 3 + i,
    };
    let mut t = "What you remember about the person:".to_owned();
    for (k, it) in items.iter().take(n.min(items.len())).enumerate() {
        t.push_str(&format!("\n[M{}] {it}", k + 1));
    }
    Some(t)
}

#[derive(Debug, Serialize)]
struct TurnUsage {
    turn: usize,
    input_tokens: u32,
    cache_read: u32,
    cache_write: u32,
    /// The share of the input read from the cache.
    hit: f64,
    /// Input cost relative to the same tokens without caching.
    relative_cost: f64,
    error: Option<String>,
}

/// Input cost with Anthropic's cache multipliers, relative to no caching.
fn relative_cost(u: &Usage) -> f64 {
    if u.input_tokens == 0 {
        return 1.0;
    }
    let read = f64::from(u.cached_input_tokens);
    let write = f64::from(u.cache_write_tokens);
    let plain = f64::from(u.input_tokens) - read - write;
    (plain + 0.1 * read + 1.25 * write) / f64::from(u.input_tokens)
}

/// About `n` words of plan text, the same every run.
fn plan(n: usize) -> String {
    let parts = [
        "Week one: the team finalises the onboarding flow and the pricing page.",
        "Week two: invite-only beta with forty customers, daily feedback review.",
        "Week three: fix the top ten issues, write the help centre articles.",
        "Risks: the payment provider's review may take longer; support load at launch.",
        "Owners: Mira owns pricing, Jonas owns support, Leila owns the launch post.",
        "Open questions: annual discount, the free tier's limits, the press embargo.",
    ];
    let mut out = String::new();
    let mut i = 0;
    while out.split_whitespace().count() < n {
        out.push_str(parts[i % parts.len()]);
        out.push(' ');
        i += 1;
    }
    out
}

pub async fn run(a: CacheArgs) -> Result<(), String> {
    let turns = a.turns.clamp(1, QUESTIONS.len());
    let name = a.model.model_name();
    let (provider, model_ref, backend, info, local): (
        Arc<dyn dn_core::chat::ChatModel>,
        ModelRef,
        &'static str,
        serde_json::Value,
        Option<Arc<super::Loaded>>,
    ) = match a.provider {
        Provider::Anthropic => {
            let key = std::env::var(&a.anthropic_key_env).map_err(|_| {
                format!(
                    "${} is not set: the key is read from it",
                    a.anthropic_key_env
                )
            })?;
            let mut cfg = ProviderConfig::new("anthropic", ProviderKind::Anthropic);
            cfg.api_key = Some(dn_secrets::Secret::new(key));
            (
                dn_providers::build(cfg).map_err(|e| e.to_string())?,
                ModelRef::Byok {
                    provider_id: "anthropic".into(),
                    model_id: name.clone(),
                },
                "anthropic",
                serde_json::json!({ "model_id": name }),
                None,
            )
        }
        Provider::Local => {
            let m = a.model.load(Some(LOCAL_CTX)).await?;
            let loaded = Arc::new(m.chat);
            (
                Arc::new(super::compaction::Sized {
                    inner: Arc::clone(&loaded),
                    n_ctx: LOCAL_CTX,
                }),
                m.model_ref,
                m.backend,
                m.info,
                Some(loaded),
            )
        }
    };
    let parts = Parts {
        system: vec![
            "You are Almend, a helpful assistant. Answer briefly, in plain sentences.".into(),
            format!(
                "Project: Launch. Background for every answer: {}",
                plan(1500)
            ),
        ],
        knowledge: vec![Item {
            source: SourceRef::new("K1").attr("file", "launch-plan.md"),
            text: plan(2500),
        }],
        ..Default::default()
    };
    let mut history: Vec<ChatMessage> = Vec::new();
    let mut items = Vec::new();
    for (i, q) in QUESTIONS.iter().take(turns).enumerate() {
        history.push(ChatMessage::text(Role::User, *q));
        let mut turn_parts = parts.clone();
        turn_parts.profile = profile_text(a.profile, i);
        let b = TurnBuilder::new(
            Arc::clone(&provider),
            Policy::chat(),
            turn_parts,
            history.len() - 1,
            Arc::new(Estimator::default()),
            &model_ref,
        );
        let cfg = eval_config("eval.cache", &model_ref, Some(200));
        let r = run_loop_with(
            &*provider,
            &NoTools,
            &cfg,
            history.clone(),
            &b,
            &CancelToken::new(),
            &mut |_| {},
        )
        .await;
        let (u, error) = match r {
            Ok(o) => {
                history.extend(o.messages);
                (o.result.usage, None)
            }
            Err(e) => (Usage::default(), Some(e.to_string())),
        };
        let hit = if u.input_tokens == 0 {
            0.0
        } else {
            f64::from(u.cached_input_tokens) / f64::from(u.input_tokens)
        };
        eprintln!(
            "turn {}: {} in, {} from cache, {} written",
            i + 1,
            u.input_tokens,
            u.cached_input_tokens,
            u.cache_write_tokens
        );
        items.push(TurnUsage {
            turn: i + 1,
            input_tokens: u.input_tokens,
            cache_read: u.cached_input_tokens,
            cache_write: u.cache_write_tokens,
            hit,
            relative_cost: relative_cost(&u),
            error,
        });
        if items.last().is_some_and(|t| t.error.is_some()) {
            break;
        }
    }
    let input: u32 = items.iter().map(|t| t.input_tokens).sum();
    let read: u32 = items.iter().map(|t| t.cache_read).sum();
    let write: u32 = items.iter().map(|t| t.cache_write).sum();
    let total = Usage {
        input_tokens: input,
        cached_input_tokens: read,
        cache_write_tokens: write,
        ..Default::default()
    };
    // The first turn writes the cache; later turns should read most of their prompt from it.
    let later_in: u32 = items.iter().skip(1).map(|t| t.input_tokens).sum();
    let later_read: u32 = items.iter().skip(1).map(|t| t.cache_read).sum();
    let hit_after_first = if later_in == 0 {
        0.0
    } else {
        f64::from(later_read) / f64::from(later_in)
    };
    let summary = serde_json::json!({
        "model": name,
        "provider": a.provider,
        "profile": a.profile,
        "turns": items.len(),
        "input_tokens": input,
        "cache_read": read,
        "cache_write": write,
        "hit_after_first": hit_after_first,
        "relative_cost": relative_cost(&total),
    });
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&summary).unwrap_or_default()
    );
    let report = Report {
        schema: "dn.eval.v1",
        suite: "cache",
        dn_version: env!("CARGO_PKG_VERSION"),
        unix_time: crate::bench::now(),
        backend,
        model: info,
        machine: crate::bench::machine_json(),
        load_ms: None,
        summary,
        items,
    };
    let out = report.write(a.out)?;
    eprintln!("wrote {}", out.display());
    drop(provider);
    if let Some(l) = local.and_then(|l| Arc::try_unwrap(l).ok()) {
        l.unload().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frozen_profile_is_the_same_every_turn_and_a_changing_one_grows() {
        assert_eq!(profile_text(ProfileMode::None, 0), None);
        assert_eq!(
            profile_text(ProfileMode::Frozen, 0),
            profile_text(ProfileMode::Frozen, 3)
        );
        assert_ne!(
            profile_text(ProfileMode::Changing, 0),
            profile_text(ProfileMode::Changing, 1)
        );
    }

    #[test]
    fn the_cost_counts_reads_at_a_tenth_and_writes_at_one_and_a_quarter() {
        let u = |i, r, w| Usage {
            input_tokens: i,
            cached_input_tokens: r,
            cache_write_tokens: w,
            ..Default::default()
        };
        assert_eq!(relative_cost(&u(1000, 0, 0)), 1.0);
        assert!((relative_cost(&u(1000, 900, 0)) - 0.19).abs() < 1e-9);
        assert!((relative_cost(&u(1000, 0, 1000)) - 1.25).abs() < 1e-9);
        assert_eq!(relative_cost(&u(0, 0, 0)), 1.0);
    }
}
