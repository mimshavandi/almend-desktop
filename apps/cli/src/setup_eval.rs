//! `dn setup-eval`: runs a candidate helper model over the setup-helper golden set
//! (`evals/setup-helper`, ADR-0029 §6) and writes one JSON line per case plus a summary.
//!
//! Each case is asked as the app will ask it: the stand-in system prompt with the facts about
//! the machine and the picked cards, then the question alone, greedy decoding, thinking off,
//! at the helper's context. The answer is judged by the fixed rules (`dn-setup-eval`), no model
//! judges. Peak memory and time to first token are not measured here: `dn bench` does that, on
//! the processor, with the real token count of the longest case that this run reports.

use crate::{LoadArgs, resolve_model};
use clap::Args;
use dn_core::chat::{ChatMessage, ChatModel, ChatRequest, Reasoning, Role, StreamEvent};
use dn_core::model::ModelRef;
use dn_inference::{LlamaCppBackend, LoadedModel, ModelSpec, next_event};
use dn_setup_eval::{Group, Set, input, judge};
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Args)]
pub struct SetupEvalArgs {
    /// The candidate's GGUF file.
    model: String,
    /// The golden set directory.
    #[arg(long, default_value = "evals/setup-helper")]
    set: PathBuf,
    /// One JSON line per case goes here, and the summary beside it (`.summary.json`).
    #[arg(long, short)]
    out: PathBuf,
    /// Only these languages (comma-separated codes); the gates then cannot be evaluated.
    #[arg(long, value_delimiter = ',')]
    lang: Vec<String>,
    /// Only the first N cases of each language and group; for a smoke test.
    #[arg(long)]
    per_group: Option<usize>,
    /// Allow a partial run (`--lang`, `--per-group`). Without it a run that skips cases exits
    /// non-zero, so a skipped run is never mistaken for a result.
    #[arg(long)]
    partial: bool,
    /// The most tokens an answer may have.
    #[arg(long, default_value_t = 400)]
    max_tokens: u32,
    #[command(flatten)]
    load: LoadArgs,
}

#[derive(Serialize)]
struct Line<'a> {
    id: &'a str,
    lang: &'a str,
    group: &'a str,
    input_tokens: u32,
    output_tokens: u32,
    first_token_ms: f64,
    answer: &'a str,
    failures: Vec<String>,
}

#[derive(Serialize)]
struct Summary {
    model: String,
    prompt_version: &'static str,
    cases_run: usize,
    complete: bool,
    /// Per language and group: failures out of cases.
    results: BTreeMap<String, BTreeMap<String, (usize, usize)>>,
    /// The verdict of every gate, only when the whole set ran.
    gates: Option<Vec<GateLine>>,
    all_passed: Option<bool>,
    longest_input_tokens: u32,
    longest_case: String,
}

#[derive(Serialize)]
struct GateLine {
    lang: String,
    group: String,
    failures: usize,
    cases: usize,
    max_failures: usize,
    passed: bool,
}

pub async fn run(a: SetupEvalArgs) -> Result<(), String> {
    let set = Set::read(&a.set).map_err(|e| e.to_string())?;
    let path = resolve_model(&a.model)?;
    let checked = a.load.check(&path).await?;
    let (mut opts, _) = a
        .load
        .with_ctx(set.gates.context_tokens)
        .auto_options(&path)?;
    checked.confirm_load(&mut opts)?;
    let m = LoadedModel::load(
        Arc::new(LlamaCppBackend::new()),
        &ModelSpec::gguf(&path),
        &opts,
    )
    .await
    .map_err(|e| e.to_string())?;
    let model_ref = ModelRef::Local {
        model_id: path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    let mut out = std::io::BufWriter::new(
        std::fs::File::create(&a.out).map_err(|e| format!("{}: {e}", a.out.display()))?,
    );
    let mut seen: BTreeMap<(String, Group), usize> = BTreeMap::new();
    let (mut answered, mut failed) = (vec![], vec![]);
    let mut results: BTreeMap<String, BTreeMap<String, (usize, usize)>> = BTreeMap::new();
    let (mut longest, mut longest_case) = (0u32, String::new());
    let t_all = Instant::now();
    for case in &set.cases {
        let lang = case.lang.code().to_string();
        if !a.lang.is_empty() && !a.lang.contains(&lang) {
            continue;
        }
        let n = seen.entry((lang.clone(), case.group)).or_default();
        if a.per_group.is_some_and(|k| *n >= k) {
            continue;
        }
        *n += 1;
        let inp = input(case);
        let t0 = Instant::now();
        let mut s = m.chat(ChatRequest {
            thinking: None,
            model: model_ref.clone(),
            messages: vec![
                ChatMessage::text(Role::System, inp.system.clone()),
                ChatMessage::text(Role::User, inp.user.clone()),
            ],
            tools: vec![],
            max_tokens: Some(a.max_tokens),
            temperature: Some(0.0),
            response_schema: None,
            reasoning: Reasoning::Off,
            caller: "setup-eval".into(),
            cache_prefix: None,
            adapter: None,
            native_web_search: None,
        });
        let (mut text, mut first, mut usage) = (String::new(), None, None);
        while let Some(ev) = next_event(&mut s).await {
            match ev.map_err(|e| format!("{}: {e}", case.id))? {
                StreamEvent::TextDelta { text: t } => {
                    first.get_or_insert_with(Instant::now);
                    text.push_str(&t);
                }
                StreamEvent::ReasoningDelta { .. } => {
                    first.get_or_insert_with(Instant::now);
                }
                StreamEvent::Done { usage: u, .. } => usage = Some(u),
                _ => {}
            }
        }
        let usage = usage.ok_or_else(|| format!("{}: no usage report", case.id))?;
        let judged = judge(&set, case, &text);
        if usage.input_tokens > longest {
            longest = usage.input_tokens;
            longest_case = case.id.clone();
        }
        let fails: Vec<String> = judged.failures.iter().map(|f| format!("{f:?}")).collect();
        let r = results
            .entry(lang.clone())
            .or_default()
            .entry(case.group.key().to_string())
            .or_default();
        r.1 += 1;
        answered.push(case.id.clone());
        if !judged.passed() {
            r.0 += 1;
            failed.push(case.id.clone());
        }
        let line = Line {
            id: &case.id,
            lang: &lang,
            group: case.group.key(),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            first_token_ms: first.map(|f| (f - t0).as_secs_f64() * 1e3).unwrap_or(0.0),
            answer: &text,
            failures: fails,
        };
        writeln!(
            out,
            "{}",
            serde_json::to_string(&line).map_err(|e| e.to_string())?
        )
        .map_err(|e| e.to_string())?;
        if answered.len() % 50 == 0 {
            eprintln!(
                "[setup-eval] {} cases, {} failed, {:.0}s",
                answered.len(),
                failed.len(),
                t_all.elapsed().as_secs_f64()
            );
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    m.unload().await.map_err(|e| e.to_string())?;
    let complete = answered.len() == set.cases.len();
    let gates = if complete {
        let g = set.gates.evaluate(&set, &answered, &failed)?;
        Some(
            g.iter()
                .map(|r| GateLine {
                    lang: r.lang.code().into(),
                    group: r.group.key().into(),
                    failures: r.failures,
                    cases: r.cases,
                    max_failures: set.gates.groups[&r.group].max_failures,
                    passed: r.passed,
                })
                .collect::<Vec<_>>(),
        )
    } else {
        None
    };
    let all_passed = gates.as_ref().map(|g| g.iter().all(|l| l.passed));
    let summary = Summary {
        model: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default(),
        prompt_version: dn_setup_eval::PROMPT_VERSION,
        cases_run: answered.len(),
        complete,
        results,
        gates,
        all_passed,
        longest_input_tokens: longest,
        longest_case,
    };
    let sp = a.out.with_extension("summary.json");
    std::fs::write(
        &sp,
        serde_json::to_string_pretty(&summary).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("{}: {e}", sp.display()))?;
    eprintln!(
        "[setup-eval] {} cases, {} failed; gates {}; longest input {} tokens ({})",
        summary.cases_run,
        failed.len(),
        match summary.all_passed {
            Some(true) => "ALL PASSED",
            Some(false) => "not all passed",
            None => "not evaluated (partial run)",
        },
        summary.longest_input_tokens,
        summary.longest_case
    );
    if !complete && !a.partial {
        return Err(format!(
            "only {} of {} cases were run; add --partial if that is intended",
            summary.cases_run,
            set.cases.len()
        ));
    }
    Ok(())
}
