//! `dn eval blocks` (ADR-0034, #1075): does a model use `show_block` when a block helps, and
//! leave it alone when plain text is better? Each case is one request run through the agent loop
//! with the real `show_block` tool (the description and schema the app sends, and the engine's
//! own check as the tool's answer), so a refused call comes back to the model as it does in chat.
//!
//! A case that expects a component is **right** when the model made an accepted call for that
//! component; **accepted first time** when its first call passed. A case that expects none is a
//! **false positive** when the model called `show_block` at all. Whether the numbers and labels
//! in the block match the request is not judged. One set of prompts, written once and kept apart
//! from the ones the schema was tuned on: a small sample, so differences of a few cases between
//! models or runs are within noise.

use super::{ModelArgs, Report, eval_config, turn_with_messages};
use clap::Args;
use dn_agent::{BoxFuture, ToolContext, ToolExecutor, ToolOutput};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, Role, ToolCall, ToolSpec};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Instant;

pub const FORMAT: &str = "dn.eval-blocks.v1";
const BUILTIN: &str = include_str!("../../eval/blocks.default.json");

#[derive(Args)]
pub struct BlocksArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// The cases (`dn.eval-blocks.v1`); default: the built-in set.
    #[arg(long)]
    cases: Option<PathBuf>,
    /// Run every case this many times (default 1).
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    repeats: u32,
    /// Sampling temperature (default 0, greedy).
    #[arg(long)]
    temperature: Option<f32>,
    /// Report path (default: eval-blocks-<time>.json).
    #[arg(long, short)]
    out: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseFile {
    pub schema: String,
    pub system: String,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub ask: String,
    /// The component that fits, or `null` when plain text is better.
    pub expect: Option<String>,
}

pub fn parse(json: &str) -> Result<CaseFile, String> {
    let f: CaseFile = serde_json::from_str(json).map_err(|e| format!("block cases: {e}"))?;
    if f.schema != FORMAT {
        return Err(format!("block cases: schema is {}, not {FORMAT}", f.schema));
    }
    let known = [
        "Chart",
        "KPI",
        "Table",
        "Status",
        "List",
        "ProgressBar",
        "ActionButton",
        "Form",
    ];
    for c in &f.cases {
        if let Some(e) = &c.expect
            && !known.contains(&e.as_str())
        {
            return Err(format!(
                "block cases: {} expects unknown component {e}",
                c.id
            ));
        }
    }
    Ok(f)
}

/// The one tool: what the app sends, answered by the engine's own check.
struct ShowBlock;

impl ToolExecutor for ShowBlock {
    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: dn_blocks::TOOL_NAME.into(),
            description: dn_blocks::TOOL_DESCRIPTION.into(),
            input_schema: dn_blocks::tool_schema().clone(),
        }]
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        let out = match dn_blocks::reply(&call.arguments) {
            Ok(t) => ToolOutput::text(t),
            Err(e) => ToolOutput::error(e),
        };
        Box::pin(std::future::ready(Ok(out)))
    }
}

/// What the model did with `show_block` in one run: each call's verdict, in order.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
struct Calls {
    /// `Some(component)` for a call that passed, `None` for one that was refused.
    verdicts: Vec<Option<String>>,
    /// The first refusal's first problem, if any.
    first_problem: Option<String>,
    /// The first call's arguments, as the model wrote them (to see what a refusal was).
    first_call: Option<serde_json::Value>,
}

fn calls_of(messages: &[ChatMessage]) -> Calls {
    let first_call = messages
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .find(|c| c.name == dn_blocks::TOOL_NAME)
        .map(|c| c.arguments.clone());
    let mut out = Calls {
        first_call,
        ..Calls::default()
    };
    for c in messages
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .filter(|c| c.name == dn_blocks::TOOL_NAME)
    {
        match dn_blocks::check_value(&c.arguments) {
            Ok(b) => out
                .verdicts
                .push(b.component["component"].as_str().map(str::to_owned)),
            Err(p) => {
                out.verdicts.push(None);
                out.first_problem.get_or_insert_with(|| p[0].clone());
            }
        }
    }
    out
}

#[derive(Clone, Debug, Serialize)]
struct RunResult {
    called: usize,
    accepted_first: bool,
    /// A call for the expected component passed (a case that expects none: never).
    right: bool,
    /// The case expects none and the model called the tool anyway.
    false_positive: bool,
    components: Vec<Option<String>>,
    first_problem: Option<String>,
    first_call: Option<serde_json::Value>,
    steps: u32,
    wall_ms: f64,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct Item {
    id: String,
    ask: String,
    expect: Option<String>,
    runs: Vec<RunResult>,
}

fn judge(expect: &Option<String>, c: &Calls) -> (bool, bool, bool) {
    let accepted_first = matches!(c.verdicts.first(), Some(Some(_)));
    let right = match expect {
        Some(e) => c.verdicts.iter().flatten().any(|v| v == e),
        None => false,
    };
    let false_positive = expect.is_none() && !c.verdicts.is_empty();
    (accepted_first, right, false_positive)
}

async fn run_case(
    model: &dyn dn_core::chat::ChatModel,
    cfg: &dn_agent::LoopConfig,
    system: &str,
    case: &Case,
) -> RunResult {
    let history = vec![
        ChatMessage::text(Role::System, system),
        ChatMessage::text(Role::User, &case.ask),
    ];
    let t = Instant::now();
    let (turn, messages) = turn_with_messages(model, &ShowBlock, cfg, history).await;
    let calls = calls_of(&messages);
    let (accepted_first, right, false_positive) = judge(&case.expect, &calls);
    RunResult {
        called: calls.verdicts.len(),
        accepted_first,
        right,
        false_positive,
        components: calls.verdicts,
        first_problem: calls.first_problem,
        first_call: calls.first_call,
        steps: turn.result.steps,
        wall_ms: t.elapsed().as_secs_f64() * 1e3,
        error: turn.error,
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
struct Totals {
    /// Cases that expect a block: runs, runs that ended with the right component accepted, and
    /// runs whose first call passed.
    wanted_runs: usize,
    wanted_right: usize,
    wanted_accepted_first: usize,
    /// Cases that expect none: runs, and runs that called the tool anyway.
    plain_runs: usize,
    false_positives: usize,
    /// Refused calls in all runs.
    refused_calls: usize,
}

fn totals(items: &[Item]) -> Totals {
    let mut t = Totals::default();
    for i in items {
        for r in &i.runs {
            t.refused_calls += r.components.iter().filter(|c| c.is_none()).count();
            if i.expect.is_some() {
                t.wanted_runs += 1;
                t.wanted_right += usize::from(r.right);
                t.wanted_accepted_first += usize::from(r.accepted_first);
            } else {
                t.plain_runs += 1;
                t.false_positives += usize::from(r.false_positive);
            }
        }
    }
    t
}

/// SHA-256 (hex) of what the model was shown: the tool description and its schema. Recorded in
/// every report so a result can be tied to the wording that produced it.
fn tool_hashes() -> (String, String) {
    let hex = |b: &[u8]| {
        Sha256::digest(b)
            .iter()
            .map(|x| format!("{x:02x}"))
            .collect::<String>()
    };
    (
        hex(dn_blocks::TOOL_DESCRIPTION.as_bytes()),
        hex(dn_blocks::tool_schema().to_string().as_bytes()),
    )
}

pub async fn run(a: BlocksArgs) -> Result<(), String> {
    let file = match &a.cases {
        Some(p) => {
            parse(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?
        }
        None => parse(BUILTIN)?,
    };
    let m = a.model.load(Some(8192)).await?;
    // One call, its answer, and a second try after a refusal.
    let mut cfg = eval_config("eval.blocks", &m.model_ref, Some(1024));
    cfg.max_steps = 3;
    if let Some(t) = a.temperature {
        cfg.temperature = Some(t);
    }
    let mut items: Vec<Item> = file
        .cases
        .iter()
        .map(|c| Item {
            id: c.id.clone(),
            ask: c.ask.clone(),
            expect: c.expect.clone(),
            runs: vec![],
        })
        .collect();
    for _ in 0..a.repeats {
        for (c, item) in file.cases.iter().zip(items.iter_mut()) {
            let r = run_case(&m.chat, &cfg, &file.system, c).await;
            println!(
                "{:<16} expect {:<12} called {} -> {}",
                c.id,
                c.expect.as_deref().unwrap_or("-"),
                r.called,
                r.components
                    .iter()
                    .map(|c| c.as_deref().unwrap_or("refused"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            item.runs.push(r);
        }
    }
    let t = totals(&items);
    println!(
        "block wanted: right {}/{}, first call accepted {}/{} · plain text better: false positives {}/{} · refused calls {}",
        t.wanted_right,
        t.wanted_runs,
        t.wanted_accepted_first,
        t.wanted_runs,
        t.false_positives,
        t.plain_runs,
        t.refused_calls
    );
    // Only the built-in set's counts mean what the thresholds say.
    let n = |x: usize| u32::try_from(x).unwrap_or(u32::MAX);
    let qualifies = a.cases.is_none()
        && dn_blocks::qualifies(
            n(t.wanted_right),
            n(t.wanted_runs),
            n(t.false_positives),
            n(t.plain_runs),
        );
    println!(
        "gets the block tool in the app (right >= {}/{}, false positives <= {}/{}): {}",
        dn_blocks::MIN_RIGHT,
        dn_blocks::EVAL_WANTED,
        dn_blocks::MAX_FALSE_POSITIVES,
        dn_blocks::EVAL_PLAIN,
        if qualifies { "yes" } else { "no" }
    );
    let (description_sha256, schema_sha256) = tool_hashes();
    let summary = serde_json::json!({
        "totals": t,
        "repeats": a.repeats,
        "qualifies": qualifies,
        "tool_description_sha256": description_sha256,
        "tool_schema_sha256": schema_sha256,
    });
    let report = Report::new("blocks", &m, summary, items);
    let path = report.write(a.out)?;
    println!("report: {}", path.display());
    m.chat.unload().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(args: serde_json::Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: dn_blocks::TOOL_NAME.into(),
            arguments: args,
        }
    }

    fn block(c: serde_json::Value) -> serde_json::Value {
        json!({"version":"1.0","createSurface":{"surfaceId":"s","catalogId":dn_blocks::CATALOG_ID,"components":[c]}})
    }

    fn msgs(calls: Vec<ToolCall>) -> Vec<ChatMessage> {
        let mut m = ChatMessage::text(Role::Assistant, "");
        m.tool_calls = calls;
        vec![m]
    }

    #[test]
    fn the_hashes_are_stable_hex_of_what_the_model_sees() {
        let (d, s) = tool_hashes();
        assert_eq!((d.len(), s.len()), (64, 64));
        assert_eq!(tool_hashes(), (d.clone(), s));
        eprintln!("tool description sha256: {d}");
    }

    #[test]
    fn the_built_in_set_is_consistent() {
        let f = parse(BUILTIN).unwrap();
        let wanted: std::collections::BTreeSet<_> =
            f.cases.iter().filter_map(|c| c.expect.clone()).collect();
        // Every component is asked for, and there are cases where no block is wanted.
        assert_eq!(wanted.len(), 8, "{wanted:?}");
        let plain = f.cases.iter().filter(|c| c.expect.is_none()).count();
        // The bar (`dn_blocks::{MIN_RIGHT, MAX_FALSE_POSITIVES}`) is "of 14" and "of 12": the
        // fixture and the constants are pinned to those numbers, so neither can drift alone.
        assert_eq!((dn_blocks::EVAL_WANTED, dn_blocks::EVAL_PLAIN), (14, 12));
        assert_eq!((f.cases.len() - plain, plain), (14, 12));
        assert_eq!(plain, dn_blocks::EVAL_PLAIN as usize);
        assert_eq!(f.cases.len() - plain, dn_blocks::EVAL_WANTED as usize);
        let mut ids: Vec<_> = f.cases.iter().map(|c| &c.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), f.cases.len());
    }

    #[test]
    fn a_passed_call_for_the_expected_component_is_right_and_a_refused_one_is_not() {
        let ok = call(block(json!({"id":"root","component":"List","items":["a"]})));
        let bad = call(block(json!({"id":"root","component":"Video"})));
        let c = calls_of(&msgs(vec![bad.clone(), ok.clone()]));
        assert_eq!(c.verdicts, vec![None, Some("List".into())]);
        assert!(c.first_problem.is_some());
        let (first, right, fp) = judge(&Some("List".into()), &c);
        assert!(
            !first && right && !fp,
            "refused first, right after the retry"
        );
        let (_, right, _) = judge(&Some("Table".into()), &c);
        assert!(!right, "the wrong component is not right");
        let c = calls_of(&msgs(vec![ok]));
        let (first, _, _) = judge(&Some("List".into()), &c);
        assert!(first);
    }

    #[test]
    fn a_call_when_none_was_wanted_is_a_false_positive_even_if_it_passed() {
        let ok = call(block(
            json!({"id":"root","component":"Status","level":"ok","title":"Hi"}),
        ));
        let c = calls_of(&msgs(vec![ok]));
        assert_eq!(judge(&None, &c), (true, false, true));
        assert_eq!(judge(&None, &calls_of(&[])), (false, false, false));
    }

    #[test]
    fn totals_keep_wanted_and_plain_cases_apart() {
        let run = |right, first, fp, comps: Vec<Option<String>>| RunResult {
            called: comps.len(),
            accepted_first: first,
            right,
            false_positive: fp,
            components: comps,
            first_problem: None,
            first_call: None,
            steps: 1,
            wall_ms: 1.0,
            error: None,
        };
        let items = vec![
            Item {
                id: "a".into(),
                ask: "".into(),
                expect: Some("List".into()),
                runs: vec![run(true, false, false, vec![None, Some("List".into())])],
            },
            Item {
                id: "b".into(),
                ask: "".into(),
                expect: None,
                runs: vec![run(false, true, true, vec![Some("KPI".into())])],
            },
        ];
        let t = totals(&items);
        assert_eq!(
            (t.wanted_runs, t.wanted_right, t.wanted_accepted_first),
            (1, 1, 0)
        );
        assert_eq!(
            (t.plain_runs, t.false_positives, t.refused_calls),
            (1, 1, 1)
        );
    }
}
