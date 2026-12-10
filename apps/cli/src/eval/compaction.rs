//! `dn eval compaction` (#510 step 3, ADR-0020 §3): whether a long chat keeps working once
//! its earlier messages are summarised, on the model itself.
//!
//! Synthetic chats, generated deterministically here (nothing to download): a person
//! gives six facts (a flight number, a name, a budget, an address, a code, a weekday) early
//! in the chat, among longer filler exchanges, until the chat is about 1.6 times what the
//! model reads at the small context. Then, through the app's own path
//! ([`dn_runtime::TurnBuilder`] with the chat policy and a compactor):
//! - **compacted:** the chat is read at `--small-ctx`, so its oldest part is
//!   summarised; each fact is asked for, with the summary and the recent turns;
//! - **whole:** the same questions over the whole chat at `--full-ctx`, where it fits:
//!   the upper bound.
//!
//! Scores, per fact, by whether the expected value appears (case and spacing ignored):
//! `retained` (in the summary), `recall_compacted` and `recall_whole` (in the answer).
//! Nothing is sent anywhere.

use super::{ModelArgs, Report, eval_config};
use clap::Args;
use dn_agent::{CancelToken, NoTools, run_loop_with};
use dn_core::CoreError;
use dn_core::chat::{
    BoxFuture, ChatMessage, ChatModel, ChatRequest, EventStream, LimitSource, ModelLimits, Role,
};
use dn_core::model::ModelRef;
use dn_runtime::{Compaction, Compactor, Estimator, Parts, Policy, TurnBuilder};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Room for an answer: a short sentence.
const ANSWER_TOKENS: u32 = 96;

#[derive(Args)]
pub struct CompactionArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// The small context the chat is read at, so it must be summarised.
    #[arg(long, default_value_t = 8192)]
    small_ctx: u32,
    /// The context the whole chat is read at (loaded), for the upper bound.
    #[arg(long, default_value_t = 16384)]
    full_ctx: u32,
    /// Chats to generate.
    #[arg(long, default_value_t = 10)]
    cases: u32,
    /// The first chat's seed; chat `i` uses `seed + i`.
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// Report path (default `eval-compaction-<unix time>.json`).
    #[arg(long)]
    out: Option<PathBuf>,
}

/// One fact: said early in the chat, asked for at the end.
#[derive(Clone, Debug, Serialize)]
struct Fact {
    said: String,
    question: String,
    expected: String,
}

#[derive(Debug, Serialize)]
struct FactResult {
    question: String,
    expected: String,
    retained: bool,
    recall_compacted: bool,
    recall_whole: bool,
    answer_compacted: String,
    answer_whole: String,
}

#[derive(Debug, Serialize)]
struct Item {
    case: u32,
    messages: usize,
    /// How many of the messages the summary covers.
    covers: Option<usize>,
    summary: Option<String>,
    summary_ms: Option<f64>,
    error: Option<String>,
    facts: Vec<FactResult>,
}

/// A small deterministic generator (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[(self.next() % xs.len() as u64) as usize]
    }
    fn num(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.next() % (hi - lo + 1)
    }
}

const NAMES: &[&str] = &[
    "Ingrid",
    "Tomasz",
    "Leilani",
    "Oluwaseun",
    "Marguerite",
    "Dmitri",
    "Anouk",
    "Rafferty",
];
const STREETS: &[&str] = &[
    "Kastanienallee",
    "Harbour Lane",
    "Rue Daguerre",
    "Via Solferino",
    "Prinsengracht",
    "Calle Mayor",
];
const DAYS: &[&str] = &["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"];
const AIRLINES: &[&str] = &["LH", "KL", "AF", "IB", "SK", "OS"];
const TOPICS: &[&str] = &[
    "how to keep basil alive on a windowsill",
    "the difference between a Roth and a traditional pension account",
    "why sourdough needs a long rise",
    "how to plan a three-day walk in the Lake District",
    "what makes a good cover letter",
    "how heat pumps work in cold weather",
    "how to teach a child to ride a bike",
    "the history of the Hanseatic League",
];

fn facts(r: &mut Rng) -> Vec<Fact> {
    let flight = format!("{} {}", r.pick(AIRLINES), r.num(1000, 9999));
    let sister = r.pick(NAMES).to_owned();
    let budget = format!("{}", r.num(12, 98) * 100);
    let street = r.pick(STREETS).to_owned();
    let number = r.num(2, 199);
    let code = format!("{}", r.num(1000, 9999));
    let colleague = r.pick(NAMES).to_owned();
    let day = r.pick(DAYS).to_owned();
    vec![
        Fact {
            said: format!("By the way, my flight on the 14th is {flight}."),
            question: "What's my flight number?".into(),
            expected: flight,
        },
        Fact {
            said: format!("My sister {sister} is coming to visit next month."),
            question: "What's my sister's name?".into(),
            expected: sister,
        },
        Fact {
            said: format!("The budget for the team offsite is {budget} euros."),
            question: "What's the budget for the team offsite, in euros?".into(),
            expected: budget,
        },
        Fact {
            said: format!("Our office is moving to {street} {number} in spring."),
            question: "Which street is our office moving to?".into(),
            expected: street,
        },
        Fact {
            said: format!("Note for later: my gym locker code is {code}."),
            question: "What's my gym locker code?".into(),
            expected: code,
        },
        Fact {
            said: format!("The review with {colleague} moved to {day}."),
            question: format!("Which day did the review with {colleague} move to?"),
            expected: day,
        },
    ]
}

/// A chat of about `chars` characters: the facts in its first half, each in its own
/// exchange, among filler exchanges.
fn chat(seed: u64, chars: usize) -> (Vec<ChatMessage>, Vec<Fact>) {
    let mut r = Rng(seed);
    let fs = facts(&mut r);
    let mut v = Vec::new();
    let mut len = 0;
    let mut said = 0;
    let mut i = 0;
    while len < chars || said < fs.len() {
        let half = len < chars / 2;
        let (q, a) = if said < fs.len() && (half || len >= chars) && i % 2 == 1 {
            said += 1;
            (
                fs[said - 1].said.clone(),
                "Noted, I'll keep that in mind.".to_owned(),
            )
        } else {
            let topic = r.pick(TOPICS);
            (
                format!("Can you explain {topic}? Keep it practical."),
                format!(
                    "Here's a practical overview of {topic}. {}",
                    "Start with the basics, check what you have, and change one thing at a \
                     time so you can tell what works. "
                        .repeat(8)
                ),
            )
        };
        len += q.len() + a.len();
        v.push(ChatMessage::text(Role::User, q));
        v.push(ChatMessage::text(Role::Assistant, a));
        i += 1;
    }
    (v, fs)
}

fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn holds(text: &str, expected: &str) -> bool {
    norm(text).contains(&norm(expected))
}

/// The model with a context size the assembler reads (the eval loads it with `full_ctx`).
pub(super) struct Sized {
    pub(super) inner: Arc<super::Loaded>,
    pub(super) n_ctx: u32,
}

impl ChatModel for Sized {
    fn chat(&self, req: ChatRequest) -> EventStream {
        self.inner.chat(req)
    }
    fn limits<'a>(&'a self, _m: &'a ModelRef) -> BoxFuture<'a, ModelLimits> {
        let n = self.n_ctx;
        Box::pin(async move { ModelLimits::known(n, LimitSource::Loaded) })
    }
    fn count_tokens(&self, req: &ChatRequest) -> Option<Result<u32, CoreError>> {
        self.inner.count_tokens(req)
    }
}

/// Keeps the last summary in memory.
#[derive(Default)]
struct Kept(Mutex<Option<Compaction>>);

impl Compactor for Kept {
    fn save(&self, c: &Compaction) -> Result<(), CoreError> {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = Some(c.clone());
        Ok(())
    }
}

/// One answer through the app's path: `history` (the turns, then the question).
async fn ask(
    model: Arc<dyn ChatModel>,
    model_ref: &ModelRef,
    summary: Option<String>,
    history: Vec<ChatMessage>,
    compactor: Option<Arc<Kept>>,
) -> Result<String, String> {
    let parts = Parts {
        system: vec!["You are Almend, a helpful assistant. Answer briefly.".into()],
        summary,
        ..Default::default()
    };
    let turns = history.len() - 1;
    let mut b = TurnBuilder::new(
        Arc::clone(&model),
        Policy::chat(),
        parts,
        turns,
        Arc::new(Estimator::default()),
        model_ref,
    );
    if let Some(c) = compactor {
        b = b.with_compactor(c);
    }
    let cfg = eval_config("eval.compaction", model_ref, Some(ANSWER_TOKENS));
    run_loop_with(
        &*model,
        &NoTools,
        &cfg,
        history,
        &b,
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .map(|o| o.final_text)
    .map_err(|e| e.to_string())
}

pub async fn run(a: CompactionArgs) -> Result<(), String> {
    if a.full_ctx <= a.small_ctx {
        return Err("--full-ctx must be larger than --small-ctx".into());
    }
    let m = a.model.load(Some(a.full_ctx)).await?;
    let model_ref = m.model_ref.clone();
    let loaded = Arc::new(m.chat);
    let small: Arc<dyn ChatModel> = Arc::new(Sized {
        inner: Arc::clone(&loaded),
        n_ctx: a.small_ctx,
    });
    let whole: Arc<dyn ChatModel> = Arc::new(Sized {
        inner: Arc::clone(&loaded),
        n_ctx: a.full_ctx,
    });
    // The chat policy reads 60% of a local model's context: 1.6 times that, in characters.
    let chars = (f64::from(a.small_ctx) * 0.6 * 1.6 * 4.0) as usize;
    let mut items = Vec::new();
    for case in 0..a.cases {
        let (history, fs) = chat(a.seed + u64::from(case), chars);
        eprintln!("case {}/{}: {} messages", case + 1, a.cases, history.len());
        // Compact once, on the first question, as the app would.
        let kept = Arc::new(Kept::default());
        let mut first = history.clone();
        first.push(ChatMessage::text(Role::User, fs[0].question.clone()));
        let t0 = Instant::now();
        let r = ask(
            Arc::clone(&small),
            &model_ref,
            None,
            first,
            Some(Arc::clone(&kept)),
        )
        .await;
        let summary_ms = t0.elapsed().as_secs_f64() * 1e3;
        let c = kept.0.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let mut item = Item {
            case,
            messages: history.len(),
            covers: c.as_ref().map(|c| c.covers),
            summary: c.as_ref().map(|c| c.summary.clone()),
            summary_ms: c.as_ref().map(|_| summary_ms),
            error: r.as_ref().err().cloned(),
            facts: Vec::new(),
        };
        if c.is_none() && item.error.is_none() {
            item.error =
                Some("the chat wasn't summarised: make it longer or --small-ctx smaller".into());
        }
        for f in &fs {
            let (answer_compacted, recall_compacted) = match &c {
                Some(c) => {
                    let mut h = history[c.covers..].to_vec();
                    h.push(ChatMessage::text(Role::User, f.question.clone()));
                    let t = ask(
                        Arc::clone(&small),
                        &model_ref,
                        Some(c.summary.clone()),
                        h,
                        None,
                    )
                    .await
                    .unwrap_or_else(|e| format!("error: {e}"));
                    let ok = holds(&t, &f.expected);
                    (t, ok)
                }
                None => (String::new(), false),
            };
            let mut h = history.clone();
            h.push(ChatMessage::text(Role::User, f.question.clone()));
            let answer_whole = ask(Arc::clone(&whole), &model_ref, None, h, None)
                .await
                .unwrap_or_else(|e| format!("error: {e}"));
            item.facts.push(FactResult {
                question: f.question.clone(),
                expected: f.expected.clone(),
                retained: c.as_ref().is_some_and(|c| holds(&c.summary, &f.expected)),
                recall_compacted,
                recall_whole: holds(&answer_whole, &f.expected),
                answer_compacted,
                answer_whole,
            });
        }
        items.push(item);
    }
    let all: Vec<&FactResult> = items.iter().flat_map(|i| &i.facts).collect();
    let rate = |f: fn(&FactResult) -> bool| {
        if all.is_empty() {
            0.0
        } else {
            all.iter().filter(|r| f(r)).count() as f64 / all.len() as f64
        }
    };
    let summarised = items.iter().filter(|i| i.summary.is_some()).count();
    let ms: Vec<f64> = items.iter().filter_map(|i| i.summary_ms).collect();
    let summary = serde_json::json!({
        "ctx": a.small_ctx,
        "full_ctx": a.full_ctx,
        "cases": a.cases,
        "summarised": summarised,
        "facts": all.len(),
        "retained": rate(|r| r.retained),
        "recall_compacted": rate(|r| r.recall_compacted),
        "recall_whole": rate(|r| r.recall_whole),
        "summary_ms_p50": super::percentile(&ms, 50.0),
    });
    eprintln!(
        "{}",
        serde_json::to_string_pretty(&summary).unwrap_or_default()
    );
    let report = Report {
        schema: "dn.eval.v1",
        suite: "compaction",
        dn_version: env!("CARGO_PKG_VERSION"),
        unix_time: crate::bench::now(),
        backend: m.backend,
        model: m.info,
        machine: crate::bench::machine_json(),
        load_ms: m.load_ms,
        summary,
        items,
    };
    let out = report.write(a.out)?;
    eprintln!("wrote {}", out.display());
    drop((small, whole));
    if let Ok(l) = Arc::try_unwrap(loaded) {
        l.unload().await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(m: &ChatMessage) -> String {
        m.content
            .iter()
            .filter_map(|p| match p {
                dn_core::chat::ContentPart::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_chat_says_every_fact_early_and_is_the_same_for_a_seed() {
        let (a, fa) = chat(7, 30_000);
        let (b, _) = chat(7, 30_000);
        assert_eq!(
            serde_json::to_string(&a).unwrap(),
            serde_json::to_string(&b).unwrap()
        );
        let len: usize = a.iter().map(|m| text(m).len()).sum();
        assert!(len >= 30_000);
        let half = a.len() / 2;
        for f in &fa {
            let at = a.iter().position(|m| text(m) == f.said).expect("said");
            assert!(at < half, "{} at {at} of {}", f.said, a.len());
            assert_eq!(a[at].role, Role::User);
        }
        assert_ne!(chat(8, 30_000).1[0].expected, fa[0].expected);
    }

    #[test]
    fn a_value_counts_whatever_its_case_and_spacing() {
        assert!(holds("Your flight is lh  2024.", "LH 2024"));
        assert!(!holds("Your flight is LH 2025.", "LH 2024"));
    }
}
