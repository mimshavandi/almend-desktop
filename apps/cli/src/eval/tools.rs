//! `dn eval tools` (#512): does tool search help or hurt a model's choice of tool? Each case
//! is a request with the one tool that fits it (or none), against a catalogue of tools from
//! many services. Every case runs twice through the agent loop (the app's path):
//!
//! - **all**: every tool schema is sent, as before tool search;
//! - **search**: the model gets the built-in tools and `search_tools`, and finds the rest
//!   ([`dn_agent::SearchingTools`] with the local cap), as chat does now.
//!
//! A case is right when the first tool the model calls (other than `search_tools`) is the
//! expected one, or when it calls none and none was expected. Tools answer with a fixed
//! "done", so nothing runs. The report gives accuracy per mode, how often the model
//! searched, steps, tokens and time.

use super::{ModelArgs, Report, eval_config, turn_with};
use clap::Args;
use dn_agent::{BoxFuture, SearchingTools, ToolContext, ToolExecutor, ToolOutput};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, Role, ToolCall, ToolSpec};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

pub const FORMAT: &str = "dn.eval-tools.v1";
const BUILTIN: &str = include_str!("../../eval/tools.default.json");
/// The cap chat uses for local models (apps/desktop `LOCAL_TOOL_CAP`).
pub const LOCAL_CAP: usize = 5;

#[derive(Args)]
pub struct ToolsArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// The cases (`dn.eval-tools.v1`); default: the built-in set.
    #[arg(long)]
    cases: Option<PathBuf>,
    /// Searchable tools sent per step in search mode.
    #[arg(long, default_value_t = LOCAL_CAP)]
    cap: usize,
    /// In search mode, offer from the first step the tools that best match the request, as chat
    /// does for a model that runs on this computer; without it the model must call
    /// `search_tools` itself.
    #[arg(long)]
    preselect: bool,
    /// Report path (default: eval-tools-<time>.json).
    #[arg(long, short)]
    out: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseFile {
    pub schema: String,
    pub system: String,
    pub tools: Vec<ToolSpec>,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub ask: String,
    /// The tool that fits, or `null` when none does.
    pub expect: Option<String>,
}

pub fn parse(json: &str) -> Result<CaseFile, String> {
    let f: CaseFile = serde_json::from_str(json).map_err(|e| format!("tool cases: {e}"))?;
    if f.schema != FORMAT {
        return Err(format!("tool cases: schema is {}, not {FORMAT}", f.schema));
    }
    for c in &f.cases {
        if let Some(e) = &c.expect
            && !f.tools.iter().any(|t| &t.name == e)
        {
            return Err(format!("tool cases: {} expects unknown tool {e}", c.id));
        }
    }
    Ok(f)
}

/// The catalogue as a run's tools: each call is recorded and answered "done".
struct Recorder {
    tools: Vec<ToolSpec>,
    calls: Mutex<Vec<String>>,
}

impl ToolExecutor for &Recorder {
    fn tools(&self) -> Vec<ToolSpec> {
        self.tools.clone()
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(call.name.clone());
        Box::pin(std::future::ready(Ok(ToolOutput::text("done"))))
    }
}

/// What `search_tools` did, seen from the outside: the wrapper answers it, so the recorder
/// never sees it. A model that searched has a `search_tools` call in its messages.
fn searched(messages: &[ChatMessage]) -> bool {
    messages
        .iter()
        .flat_map(|m| m.tool_calls.iter())
        .any(|c| c.name == dn_agent::SEARCH_TOOL)
}

#[derive(Clone, Debug, Serialize)]
struct ModeResult {
    /// The first tool called other than `search_tools`, if any.
    called: Option<String>,
    right: bool,
    searched: bool,
    steps: u32,
    input_tokens: u64,
    output_tokens: u64,
    wall_ms: f64,
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct Item {
    id: String,
    ask: String,
    expect: Option<String>,
    all: ModeResult,
    search: ModeResult,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
struct Totals {
    n: usize,
    right: usize,
    accuracy: f64,
    /// Right among cases that expect a tool.
    tool_accuracy: f64,
    /// Calling no tool when none fits.
    no_tool_accuracy: f64,
    searched: usize,
    mean_steps: f64,
    mean_input_tokens: f64,
}

fn totals(items: &[(Option<String>, &ModeResult)]) -> Totals {
    let n = items.len();
    let frac = |num: usize, den: usize| {
        if den == 0 {
            0.0
        } else {
            num as f64 / den as f64
        }
    };
    let right = items.iter().filter(|(_, r)| r.right).count();
    let with: Vec<_> = items.iter().filter(|(e, _)| e.is_some()).collect();
    let without: Vec<_> = items.iter().filter(|(e, _)| e.is_none()).collect();
    Totals {
        n,
        right,
        accuracy: frac(right, n),
        tool_accuracy: frac(with.iter().filter(|(_, r)| r.right).count(), with.len()),
        no_tool_accuracy: frac(
            without.iter().filter(|(_, r)| r.right).count(),
            without.len(),
        ),
        searched: items.iter().filter(|(_, r)| r.searched).count(),
        mean_steps: frac(items.iter().map(|(_, r)| r.steps as usize).sum(), n),
        mean_input_tokens: if n == 0 {
            0.0
        } else {
            items
                .iter()
                .map(|(_, r)| r.input_tokens as f64)
                .sum::<f64>()
                / n as f64
        },
    }
}

async fn run_case(
    model: &dyn dn_core::chat::ChatModel,
    cfg: &dn_agent::LoopConfig,
    file: &CaseFile,
    case: &Case,
    cap: Option<usize>,
    preselect: bool,
) -> ModeResult {
    let rec = Recorder {
        tools: file.tools.clone(),
        calls: Mutex::new(Vec::new()),
    };
    let history = vec![
        ChatMessage::text(Role::System, &file.system),
        ChatMessage::text(Role::User, &case.ask),
    ];
    let t = Instant::now();
    let (turn, messages_searched) = match cap {
        None => (turn_with(model, &&rec, cfg, history).await, false),
        Some(cap) => {
            let always_on: dn_agent::tool_search::AlwaysOn =
                Box::new(|s: &ToolSpec| !s.name.starts_with("mcp__"));
            let mut tools = SearchingTools::new(&rec, always_on, cap);
            if preselect {
                tools = tools.with_request(&case.ask);
            }
            let (turn, msgs) = super::turn_with_messages(model, &tools, cfg, history).await;
            (turn, searched(&msgs))
        }
    };
    let wall_ms = t.elapsed().as_secs_f64() * 1e3;
    let called = rec
        .calls
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .first()
        .cloned();
    ModeResult {
        right: called == case.expect,
        called,
        searched: messages_searched,
        steps: turn.result.steps,
        input_tokens: u64::from(turn.result.usage.input_tokens),
        output_tokens: u64::from(turn.result.usage.output_tokens),
        wall_ms,
        error: turn.error,
    }
}

pub async fn run(a: ToolsArgs) -> Result<(), String> {
    let file = match &a.cases {
        Some(p) => {
            parse(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?
        }
        None => parse(BUILTIN)?,
    };
    let m = a.model.load(Some(8192)).await?;
    // One model call to choose and a second after the result, plus one for a search.
    let mut cfg = eval_config("eval.tools", &m.model_ref, Some(512));
    cfg.max_steps = 3;
    let mut items = Vec::new();
    for c in &file.cases {
        let all = run_case(&m.chat, &cfg, &file, c, None, false).await;
        let search = run_case(&m.chat, &cfg, &file, c, Some(a.cap), a.preselect).await;
        println!(
            "{} all {:<34} search {:<34} expect {}",
            c.id,
            all.called.as_deref().unwrap_or("-"),
            search.called.as_deref().unwrap_or("-"),
            c.expect.as_deref().unwrap_or("-")
        );
        items.push(Item {
            id: c.id.clone(),
            ask: c.ask.clone(),
            expect: c.expect.clone(),
            all,
            search,
        });
    }
    let t_all = totals(
        &items
            .iter()
            .map(|i| (i.expect.clone(), &i.all))
            .collect::<Vec<_>>(),
    );
    let t_search = totals(
        &items
            .iter()
            .map(|i| (i.expect.clone(), &i.search))
            .collect::<Vec<_>>(),
    );
    for (name, t) in [("all", &t_all), ("search", &t_search)] {
        println!(
            "{name:6} accuracy {:.2} ({}/{}) · with a tool {:.2} · no tool {:.2} · searched {} · steps {:.2} · input tokens {:.0}",
            t.accuracy,
            t.right,
            t.n,
            t.tool_accuracy,
            t.no_tool_accuracy,
            t.searched,
            t.mean_steps,
            t.mean_input_tokens
        );
    }
    let summary = serde_json::json!({
        "tools": file.tools.len(),
        "cap": a.cap,
        "preselect": a.preselect,
        "all": t_all,
        "search": t_search,
    });
    let report = Report::new("tools", &m, summary, items);
    let path = report.write(a.out)?;
    println!("report: {}", path.display());
    m.chat.unload().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_set_is_consistent() {
        let f = parse(BUILTIN).unwrap();
        assert!(
            f.tools.len() > LOCAL_CAP * 2,
            "enough tools that search kicks in"
        );
        assert!(f.cases.iter().any(|c| c.expect.is_none()));
        let mut ids: Vec<_> = f.cases.iter().map(|c| &c.id).collect();
        ids.dedup();
        assert_eq!(ids.len(), f.cases.len());
    }

    #[test]
    fn totals_split_tool_and_no_tool_cases() {
        let r = |right, searched| ModeResult {
            called: None,
            right,
            searched,
            steps: 2,
            input_tokens: 100,
            output_tokens: 10,
            wall_ms: 1.0,
            error: None,
        };
        let (a, b, c) = (r(true, true), r(false, true), r(true, false));
        let t = totals(&[(Some("x".into()), &a), (Some("y".into()), &b), (None, &c)]);
        assert_eq!((t.n, t.right, t.searched), (3, 2, 2));
        assert!((t.tool_accuracy - 0.5).abs() < 1e-9);
        assert!((t.no_tool_accuracy - 1.0).abs() < 1e-9);
    }
}
