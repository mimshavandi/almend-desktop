//! `dn eval artifacts` (ADR-0024 Amendment C.6): does a model make a free-form artifact that
//! works? Each case is a one-sentence brief run through the agent loop with the real artifact
//! tools: the real store, the real `artifact_guide` (the guides that ship in `skills/library`),
//! so the model reads the guides the way chat does.
//!
//! What this suite measures is read from what the model wrote: it made an artifact; the first
//! write was accepted; it read the design guide and the kind's guide; it asked for `storage`
//! and calls it; the page has real checkboxes; it shows no raw HTML; it doesn't rely on a form
//! submit (the sandbox blocks it). It does **not** render the page: whether a tick survives a
//! reload, keyboard use, the empty state and the layout need the sandbox's renderer, and run
//! in a browser. The report keeps the page's source for that next step.

use super::{ModelArgs, Report, eval_config, turn_with_messages};
use clap::Args;
use dn_agent::{BoxFuture, ToolContext, ToolExecutor, ToolOutput};
use dn_artifacts::{ArtifactStore, OpContext};
use dn_core::CoreError;
use dn_core::chat::{ChatMessage, Role, ToolCall, ToolSpec};
use dn_core::{Id, artifact::ArtifactVersion};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

pub const FORMAT: &str = "dn.eval-artifacts.v1";
const BUILTIN: &str = include_str!("../../eval/artifacts.default.json");
const GUIDE_PREFIX: &str = "artifact-";

#[derive(Args)]
pub struct ArtifactsArgs {
    #[command(flatten)]
    model: ModelArgs,
    /// The cases (`dn.eval-artifacts.v1`); default: the built-in set.
    #[arg(long)]
    cases: Option<PathBuf>,
    /// The skills folder with the `artifact-*` guides (default: `skills/library` in this
    /// repository).
    #[arg(long)]
    skills: Option<PathBuf>,
    /// Report path (default: eval-artifacts-<time>.json).
    #[arg(long, short)]
    out: Option<PathBuf>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaseFile {
    pub schema: String,
    pub system: String,
    /// Leave `artifact_guide` out of the tools, to measure the write tools alone.
    #[serde(default)]
    pub hide_guide: bool,
    pub cases: Vec<Case>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    /// The guide the model should read for this kind (`checklist` is `artifact-checklist`).
    pub kind: String,
    pub ask: String,
}

pub fn parse(json: &str) -> Result<CaseFile, String> {
    let f: CaseFile = serde_json::from_str(json).map_err(|e| format!("artifact cases: {e}"))?;
    if f.schema != FORMAT {
        return Err(format!(
            "artifact cases: schema is {}, not {FORMAT}",
            f.schema
        ));
    }
    Ok(f)
}

/// The guides the app ships: name to (one line, full text, short text).
struct Guides(Vec<(String, String, String, Option<String>)>);

fn load_guides(dir: &Path) -> Result<Guides, String> {
    let (skills, errors) = dn_agent::chat_skill::load_dir(dir);
    if let Some(e) = errors.first() {
        return Err(format!("skills: {e:?}"));
    }
    let mut out = Vec::new();
    for s in skills
        .into_iter()
        .filter(|s| s.name.starts_with(GUIDE_PREFIX))
    {
        let local = dn_agent::chat_skill::load_local(&dir.join(&s.name), &s)
            .map_err(|e| format!("skills: {e:?}"))?;
        let line = s.description.lines().next().unwrap_or("").trim().to_owned();
        out.push((s.name, line, s.instructions, local));
    }
    if out.is_empty() {
        return Err(format!("no artifact-* guides in {}", dir.display()));
    }
    Ok(Guides(out))
}

/// What a run did, from the tool calls.
#[derive(Default)]
struct Trace {
    calls: Vec<String>,
    guides: Vec<String>,
    /// The names the model asked `artifact_guide` for, found or not.
    guides_asked: Vec<String>,
    /// Whether each artifact create/rewrite call was accepted, in order.
    writes: Vec<bool>,
    /// Every artifact create, rewrite and update call, with whether the host accepted it.
    artifact_calls: Vec<ArtifactCall>,
    conversation: Option<Id>,
    artifact: Option<Id>,
}

struct Exec<'a> {
    conn: Mutex<dn_store::Connection>,
    guides: &'a Guides,
    local: bool,
    hide_guide: bool,
    conversation: Id,
    trace: Mutex<Trace>,
}

impl ToolExecutor for &Exec<'_> {
    fn tools(&self) -> Vec<ToolSpec> {
        let extra: Vec<(String, String)> = self
            .guides
            .0
            .iter()
            .map(|g| (g.0.clone(), g.1.clone()))
            .collect();
        dn_artifacts::tool_specs()
            .into_iter()
            .filter(|s| !(self.hide_guide && s.name == dn_artifacts::protocol::TOOL_GUIDE))
            .map(|s| {
                if s.name == dn_artifacts::protocol::TOOL_GUIDE {
                    dn_artifacts::protocol::guide_spec(&extra)
                } else {
                    s
                }
            })
            .collect()
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        let mut trace = self.trace.lock().unwrap_or_else(|p| p.into_inner());
        trace.calls.push(call.name.clone());
        let out = if call.name == dn_artifacts::protocol::TOOL_GUIDE {
            let name = call.arguments.get("name").and_then(|n| n.as_str());
            trace
                .guides_asked
                .push(name.unwrap_or("(no name)").to_owned());
            match name {
                Some(dn_artifacts::protocol::GUIDE_DOC) => {
                    trace.guides.push(dn_artifacts::protocol::GUIDE_DOC.into());
                    ToolOutput::text(dn_artifacts::protocol::DOC_GUIDE)
                }
                Some(n) => match self.guides.0.iter().find(|g| g.0 == n) {
                    Some(g) => {
                        trace.guides.push(g.0.clone());
                        let text = match (&g.3, self.local) {
                            (Some(short), true) => short,
                            _ => &g.2,
                        };
                        ToolOutput::text(text.clone())
                    }
                    None => ToolOutput::error(format!("There is no guide called `{n}`.")),
                },
                None => ToolOutput::error("Give the `name` of the guide to read."),
            }
        } else {
            let conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
            let result = dn_artifacts::execute_tool_call(
                &ArtifactStore::new(&conn),
                self.conversation,
                call,
                &OpContext::model(None),
            );
            if matches!(
                call.name.as_str(),
                dn_artifacts::protocol::TOOL_CREATE | dn_artifacts::protocol::TOOL_REWRITE
            ) {
                trace.writes.push(result.is_ok());
            }
            trace.artifact_calls.push(ArtifactCall {
                tool: call.name.clone(),
                accepted: result.is_ok(),
                refused: result
                    .as_ref()
                    .err()
                    .map(|e| e.to_string().chars().take(160).collect()),
            });
            if let Ok(a) = &result {
                trace.artifact = Some(a.artifact_id);
            }
            let text = dn_artifacts::tool_result(&result).to_string();
            if result.is_ok() {
                ToolOutput::text(text)
            } else {
                ToolOutput::error(text)
            }
        };
        trace.conversation = Some(self.conversation);
        drop(trace);
        Box::pin(std::future::ready(Ok(out)))
    }
}

/// One artifact tool call and whether the host accepted it (a call with no content is refused).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ArtifactCall {
    pub tool: String,
    pub accepted: bool,
    /// Why the host refused it, as the model was told (cut to 160 characters).
    pub refused: Option<String>,
}

/// The checks, each one yes or no, read from the page's source.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Checks {
    pub made_an_artifact: bool,
    pub first_write_accepted: bool,
    pub read_design_guide: bool,
    pub read_kind_guide: bool,
    pub asked_for_storage: bool,
    /// Asked for `storage` and calls it (no unused capability).
    pub storage_is_used: bool,
    pub has_checkboxes: bool,
    pub no_raw_html: bool,
    pub no_form_submit: bool,
}

impl Checks {
    fn all(&self) -> bool {
        self.made_an_artifact
            && self.first_write_accepted
            && self.read_design_guide
            && self.read_kind_guide
            && self.asked_for_storage
            && self.storage_is_used
            && self.has_checkboxes
            && self.no_raw_html
            && self.no_form_submit
    }
}

fn source(v: &ArtifactVersion) -> String {
    let mut s = v.content.clone();
    for f in &v.files {
        if let dn_core::artifact::FileBody::Text(t) = &f.body {
            s.push('\n');
            s.push_str(t);
        }
    }
    s
}

pub fn check(
    kind_guide: &str,
    trace_guides: &[String],
    first_ok: Option<bool>,
    v: Option<&ArtifactVersion>,
) -> Checks {
    let mut c = Checks {
        first_write_accepted: first_ok == Some(true),
        read_design_guide: trace_guides.iter().any(|g| g == "artifact-design"),
        read_kind_guide: trace_guides.iter().any(|g| g == kind_guide),
        ..Checks::default()
    };
    let Some(v) = v else { return c };
    let src = source(v);
    c.made_an_artifact = true;
    c.asked_for_storage = v
        .capabilities
        .contains(&dn_core::artifact::ArtifactCapability::Storage);
    c.storage_is_used =
        c.asked_for_storage && dn_artifacts::protocol::unused_capabilities(v).is_empty();
    // Also `type={"checkbox"}` and `type={'checkbox'}`, with or without spaces around `=`.
    let squeezed: String = src.chars().filter(|c| !c.is_whitespace()).collect();
    c.has_checkboxes = ["\"checkbox\"", "'checkbox'"].iter().any(|q| {
        ["type=", "type={", "type:"]
            .iter()
            .any(|p| squeezed.contains(&format!("{p}{q}")))
    });
    c.no_raw_html = !src.contains("dangerouslySetInnerHTML") && !src.contains("innerHTML");
    c.no_form_submit = !src.to_ascii_lowercase().contains("onsubmit");
    c
}

#[derive(Clone, Debug, Serialize)]
struct Item {
    id: String,
    ask: String,
    calls: Vec<String>,
    artifact_calls: Vec<ArtifactCall>,
    guides_read: Vec<String>,
    guides_asked: Vec<String>,
    checks: Checks,
    pass: bool,
    steps: u32,
    input_tokens: u64,
    output_tokens: u64,
    wall_ms: f64,
    error: Option<String>,
    /// The page's source, for the render step (reload, keyboard, empty state, layout).
    page: Option<String>,
}

async fn run_case(
    model: &dyn dn_core::chat::ChatModel,
    cfg: &dn_agent::LoopConfig,
    file: &CaseFile,
    guides: &Guides,
    local: bool,
    case: &Case,
) -> Item {
    let sets = [dn_store::MigrationSet::new(
        "artifact",
        dn_artifacts::migrations(),
    )];
    let conn = match dn_store::open_in_memory(&sets) {
        Ok(c) => c,
        Err(e) => return failed(case, format!("store: {e}")),
    };
    let exec = Exec {
        conn: Mutex::new(conn),
        guides,
        local,
        hide_guide: file.hide_guide,
        conversation: Id::new(),
        trace: Mutex::new(Trace::default()),
    };
    let history = vec![
        ChatMessage::text(Role::System, &file.system),
        ChatMessage::text(Role::User, &case.ask),
    ];
    let t = Instant::now();
    let (turn, _) = turn_with_messages(model, &&exec, cfg, history).await;
    let wall_ms = t.elapsed().as_secs_f64() * 1e3;
    let trace = exec.trace.lock().unwrap_or_else(|p| p.into_inner());
    let version = trace.artifact.and_then(|id| {
        let conn = exec.conn.lock().unwrap_or_else(|p| p.into_inner());
        ArtifactStore::new(&conn).latest(id).ok()
    });
    let kind_guide = format!("{GUIDE_PREFIX}{}", case.kind);
    let checks = check(
        &kind_guide,
        &trace.guides,
        trace.writes.first().copied(),
        version.as_ref(),
    );
    Item {
        id: case.id.clone(),
        ask: case.ask.clone(),
        calls: trace.calls.clone(),
        artifact_calls: trace.artifact_calls.clone(),
        guides_read: trace.guides.clone(),
        guides_asked: trace.guides_asked.clone(),
        pass: checks.all(),
        checks,
        steps: turn.result.steps,
        input_tokens: u64::from(turn.result.usage.input_tokens),
        output_tokens: u64::from(turn.result.usage.output_tokens),
        wall_ms,
        error: turn.error,
        page: version.as_ref().map(source),
    }
}

fn failed(case: &Case, error: String) -> Item {
    Item {
        id: case.id.clone(),
        ask: case.ask.clone(),
        calls: vec![],
        artifact_calls: vec![],
        guides_read: vec![],
        guides_asked: vec![],
        checks: Checks::default(),
        pass: false,
        steps: 0,
        input_tokens: 0,
        output_tokens: 0,
        wall_ms: 0.0,
        error: Some(error),
        page: None,
    }
}

pub async fn run(a: ArtifactsArgs) -> Result<(), String> {
    let file = match &a.cases {
        Some(p) => {
            parse(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?)?
        }
        None => parse(BUILTIN)?,
    };
    let dir = a.skills.clone().unwrap_or_else(|| {
        PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/library"))
    });
    let guides = load_guides(&dir)?;
    let local = a.model.is_local();
    let m = a.model.load(Some(16384)).await?;
    // Read the guides, write the page, read the result, and one repair of its own accord.
    let mut cfg = eval_config("eval.artifacts", &m.model_ref, Some(6000));
    cfg.max_steps = 8;
    let mut items = Vec::new();
    for c in &file.cases {
        let item = run_case(&m.chat, &cfg, &file, &guides, local, c).await;
        println!(
            "{} {} guides {:?} checks {:?}",
            item.id,
            if item.pass { "pass" } else { "FAIL" },
            item.guides_read,
            item.checks
        );
        items.push(item);
    }
    let n = items.len();
    let passed = items.iter().filter(|i| i.pass).count();
    let summary = serde_json::json!({
        "cases": n,
        "passed": passed,
        "local_guides": local,
        "note": "read from the page's source; reload, keyboard, empty state and layout need the renderer",
    });
    let report = Report::new("artifacts", &m, summary, items);
    let path = report.write(a.out)?;
    println!("report: {}", path.display());
    m.chat.unload().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::artifact::{ArtifactCapability, Author};

    fn version(content: &str, caps: Vec<ArtifactCapability>) -> ArtifactVersion {
        ArtifactVersion {
            n: 1,
            content: content.into(),
            files: vec![],
            capabilities: caps,
            author: Author::Model,
            parent_n: None,
            message_id: None,
            created_at: String::new(),
        }
    }

    fn guides() -> Vec<String> {
        vec!["artifact-design".into(), "artifact-checklist".into()]
    }

    #[test]
    fn the_built_in_cases_parse() {
        let f = parse(BUILTIN).unwrap();
        assert!(f.cases.iter().any(|c| c.id == "lisbon-packing-list"));
    }

    #[test]
    fn a_list_that_only_looks_like_one_fails_each_check_it_misses() {
        // The Lisbon failure: a plain list, no checkboxes, nothing saved.
        let v = version("export default () => <ul><li>Passport</li></ul>", vec![]);
        let c = check("artifact-checklist", &[], Some(true), Some(&v));
        assert!(c.made_an_artifact && c.first_write_accepted && c.no_raw_html);
        assert!(!c.has_checkboxes && !c.asked_for_storage && !c.storage_is_used);
        assert!(!c.read_design_guide && !c.read_kind_guide && !c.all());
    }

    #[test]
    fn a_working_list_passes_and_a_form_submit_or_raw_html_does_not() {
        let good = "<input type=\"checkbox\"/> window.almend.storage.set('k','v')";
        let caps = vec![ArtifactCapability::Storage];
        let v = version(good, caps.clone());
        assert!(check("artifact-checklist", &guides(), Some(true), Some(&v)).all());
        let v = version(&format!("{good} <form onSubmit={{f}}/>"), caps.clone());
        assert!(!check("artifact-checklist", &guides(), Some(true), Some(&v)).no_form_submit);
        let v = version(&format!("{good} el.innerHTML = x"), caps.clone());
        assert!(!check("artifact-checklist", &guides(), Some(true), Some(&v)).no_raw_html);
        // Asking for storage and never calling it is the unused-capability case.
        let v = version("<input type=\"checkbox\"/>", caps);
        let c = check("artifact-checklist", &guides(), Some(true), Some(&v));
        assert!(c.asked_for_storage && !c.storage_is_used);
    }

    #[test]
    fn other_ways_to_write_a_checkbox_or_a_submit_are_seen() {
        let caps = vec![ArtifactCapability::Storage];
        for src in [
            "<input type={'checkbox'} /> almend.storage",
            "<input type={\"checkbox\"} /> almend.storage",
            "<input type = \"checkbox\" /> almend.storage",
        ] {
            let c = check(
                "artifact-checklist",
                &guides(),
                Some(true),
                Some(&version(src, caps.clone())),
            );
            assert!(c.has_checkboxes, "{src}");
        }
        let v = version("<form onsubmit=\"f()\"/>", caps);
        assert!(!check("artifact-checklist", &guides(), Some(true), Some(&v)).no_form_submit);
    }

    /// Reads both guides, then makes a checklist page that asks for storage and uses it.
    struct Scripted(Mutex<u32>);
    struct Items(std::collections::VecDeque<Result<dn_core::chat::StreamEvent, CoreError>>);
    impl futures_core::Stream for Items {
        type Item = Result<dn_core::chat::StreamEvent, CoreError>;
        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            _: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            std::task::Poll::Ready(self.0.pop_front())
        }
    }
    impl dn_core::chat::ChatModel for Scripted {
        fn chat(&self, _: dn_core::chat::ChatRequest) -> dn_core::chat::EventStream {
            use dn_core::chat::{FinishReason, StreamEvent, Usage};
            let mut n = self.0.lock().unwrap();
            *n += 1;
            let call = |name: &str, args: serde_json::Value| {
                Ok(StreamEvent::ToolCall {
                    call: ToolCall {
                        id: format!("c{n}"),
                        name: name.into(),
                        arguments: args,
                    },
                })
            };
            let done = |f| {
                Ok(StreamEvent::Done {
                    finish_reason: f,
                    usage: Usage {
                        input_tokens: 10,
                        output_tokens: 2,
                        ..Default::default()
                    },
                })
            };
            let evs = match *n {
                1 => vec![
                    call(
                        "artifact_guide",
                        serde_json::json!({"name": "artifact-design"}),
                    ),
                    done(FinishReason::ToolCalls),
                ],
                2 => vec![
                    call(
                        "artifact_guide",
                        serde_json::json!({"name": "artifact-list"}),
                    ),
                    done(FinishReason::ToolCalls),
                ],
                3 => vec![
                    call(
                        "artifact_create",
                        serde_json::json!({
                            "type": "react",
                            "title": "Lisbon",
                            "content": "export default () => <input type=\"checkbox\" onChange={() => window.almend.storage.set('k','v')} />",
                            "capabilities": ["storage"]
                        }),
                    ),
                    done(FinishReason::ToolCalls),
                ],
                _ => vec![
                    Ok(StreamEvent::TextDelta {
                        text: "Done.".into(),
                    }),
                    done(FinishReason::Stop),
                ],
            };
            Box::pin(Items(evs.into()))
        }
    }

    #[tokio::test]
    async fn a_scripted_model_runs_through_run_case_and_every_check_reads_its_trace() {
        let guides = Guides(vec![
            (
                "artifact-design".into(),
                "Design.".into(),
                "Full design.".into(),
                Some("Short design.".into()),
            ),
            (
                "artifact-list".into(),
                "List.".into(),
                "Full list.".into(),
                None,
            ),
        ]);
        let file = parse(BUILTIN).unwrap();
        let case = Case {
            id: "t".into(),
            kind: "list".into(),
            ask: "A list.".into(),
        };
        let model_ref = dn_core::model::ModelRef::Local {
            model_id: "scripted".into(),
        };
        let mut cfg = eval_config("eval.artifacts", &model_ref, Some(64));
        cfg.max_steps = 8;
        let item = run_case(&Scripted(Mutex::new(0)), &cfg, &file, &guides, true, &case).await;
        assert_eq!(item.error, None);
        assert_eq!(
            item.calls,
            ["artifact_guide", "artifact_guide", "artifact_create"]
        );
        assert_eq!(item.guides_read, ["artifact-design", "artifact-list"]);
        assert!(item.checks.all(), "{:?}", item.checks);
        assert!(item.pass && item.page.as_deref().is_some_and(|p| p.contains("checkbox")));
        assert_eq!(item.steps, 4);
    }

    #[test]
    fn nothing_written_is_all_no() {
        let c = check("artifact-checklist", &guides(), None, None);
        assert_eq!(
            c,
            Checks {
                read_design_guide: true,
                read_kind_guide: true,
                ..Checks::default()
            }
        );
    }

    #[test]
    fn guides_load_with_their_short_form_and_other_skills_are_left_out() {
        let dir = std::env::temp_dir().join(format!("dn-eval-guides-{}", std::process::id()));
        let skill = |name: &str, body: &str| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(
                d.join("SKILL.md"),
                format!("---\nname: {name}\ndescription: \"About {name}.\"\nallowed-tools: []\n---\n{body}\n"),
            )
            .unwrap();
            d
        };
        let d = skill("artifact-list", "Full text.");
        std::fs::write(
            d.join("SKILL.local.md"),
            "---\nname: artifact-list\ndescription: \"About artifact-list.\"\nallowed-tools: []\n---\nShort.\n",
        )
        .unwrap();
        skill("notes", "Not a guide.");
        let g = load_guides(&dir).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(g.0.len(), 1);
        assert_eq!(g.0[0].0, "artifact-list");
        assert_eq!(g.0[0].2, "Full text.");
        assert_eq!(g.0[0].3.as_deref(), Some("Short."));
    }
}
