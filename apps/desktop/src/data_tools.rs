//! The data tools in project chats and chats with attached data files (#366, #370): `data_profile` (a fact sheet for one of the
//! project's CSV or spreadsheet files) and `data_aggregate` (one computed figure the sheet
//! doesn't have), both computed by dn-data, so the model quotes numbers instead of
//! calculating them. Read-only; they read only the local copies of the chat's own project
//! files, found by their name, never a path.

use crate::state::AppState;
use dn_agent::ToolOutput;
use dn_core::Id;
use dn_core::chat::{ToolCall, ToolSpec};
use dn_data::tool::{AGGREGATE_CAPABILITY_ID, AGGREGATE_TOOL_NAME};
use std::sync::Arc;

pub use dn_data::tool::{CAPABILITY_ID, TOOL_NAME};

/// Whether `name` is one of these tools.
pub fn is_data_tool(name: &str) -> bool {
    name == TOOL_NAME || name == AGGREGATE_TOOL_NAME
}

/// The capability id of a data tool, as manifests and skills name it.
pub fn capability_id(name: &str) -> Option<&'static str> {
    match name {
        TOOL_NAME => Some(CAPABILITY_ID),
        AGGREGATE_TOOL_NAME => Some(AGGREGATE_CAPABILITY_ID),
        _ => None,
    }
}

/// The files a chat's data tools can read: its project's files and the files attached to
/// the chat itself (#370).
pub struct DataTools {
    pub state: Arc<AppState>,
    pub project_id: Option<Id>,
    pub conversation_id: Option<Id>,
}

impl DataTools {
    /// The tools the assistant's manifest allows.
    pub fn specs(&self) -> Vec<ToolSpec> {
        let m = &self.state.agent.manifest;
        let mut v = Vec::new();
        if m.allows_tool(CAPABILITY_ID) {
            v.push(dn_data::tool::spec());
        }
        if m.allows_tool(AGGREGATE_CAPABILITY_ID) {
            v.push(dn_data::tool::aggregate_spec());
        }
        v
    }

    pub fn offers(&self, name: &str) -> bool {
        self.specs().iter().any(|s| s.name == name)
    }

    /// Whether `text`, about to go to the model, holds a secret the person didn't let
    /// through (#1244): they are asked first; with nobody to ask it is withheld.
    async fn withheld(&self, call: &ToolCall, text: &str) -> bool {
        let scope = self
            .conversation_id
            .map_or_else(|| "data".to_owned(), |c| format!("conv:{c}"));
        match (&self.state.executor, capability_id(&call.name)) {
            (Some(exec), Some(cap)) => exec.withhold_result(&scope, cap, &call.name, text).await,
            _ => dn_tools::redact::holds_secret(&serde_json::Value::String(text.to_owned()), false),
        }
    }

    /// Runs a call. Every failure is a message the model can act on (a missing file names
    /// the project's data files).
    pub async fn execute(&self, call: &ToolCall) -> ToolOutput {
        let request = match call.name.as_str() {
            TOOL_NAME => dn_data::tool::Args::parse(&call.arguments).map(Request::Profile),
            AGGREGATE_TOOL_NAME => {
                dn_data::tool::AggregateArgs::parse(&call.arguments).map(Request::Aggregate)
            }
            other => Err(format!("`{other}` isn't a data tool.")),
        };
        let request = match request {
            Ok(r) => r,
            Err(e) => return ToolOutput::error(e),
        };
        let state = Arc::clone(&self.state);
        let (project_id, conversation_id) = (self.project_id, self.conversation_id);
        // File reading and parsing are blocking, and a malformed workbook could make the
        // parser panic: off the async workers, and a panic is an error, not a crash.
        let r = tauri::async_runtime::spawn_blocking(move || {
            run(&state, project_id, conversation_id, &request)
        })
        .await;
        match r {
            Ok(Ok(text)) => {
                if self.withheld(call, &text).await {
                    ToolOutput::error(WITHHELD)
                } else {
                    ToolOutput::text(text)
                }
            }
            // An error can quote a cell: scanned like a result.
            Ok(Err(e)) => {
                if self.withheld(call, &e).await {
                    ToolOutput::error(WITHHELD)
                } else {
                    ToolOutput::error(e)
                }
            }
            Err(e) => {
                tracing::warn!("{} failed: {e}", call.name);
                ToolOutput::error("The file couldn't be read as data.")
            }
        }
    }
}

const WITHHELD: &str = "The result held what looks like a secret, and the user didn't allow it to be used. It was withheld.";

enum Request {
    Profile(dn_data::tool::Args),
    Aggregate(dn_data::tool::AggregateArgs),
}

impl Request {
    fn file(&self) -> &str {
        match self {
            Request::Profile(a) => &a.file,
            Request::Aggregate(a) => &a.file,
        }
    }
}

/// A file the data tools may read, and where it comes from.
struct Candidate {
    name: String,
    path: std::path::PathBuf,
    attached: bool,
}

/// The chat's attached files first, then its project's files.
fn candidates(
    state: &AppState,
    project_id: Option<Id>,
    conversation_id: Option<Id>,
) -> Result<Vec<Candidate>, String> {
    let db = state.db().map_err(|e| e.message)?;
    let mut out = Vec::new();
    if let (Some(c), Some(root)) = (conversation_id, state.chat_files_root()) {
        for f in
            crate::chat_files::readable(&db, c, dn_store::now_ms()).map_err(|e| e.to_string())?
        {
            out.push(Candidate {
                path: crate::chat_files::file_path(root, &f),
                name: f.name,
                attached: true,
            });
        }
    }
    if let (Some(p), Some(root)) = (project_id, state.project_files_root()) {
        for f in dn_store::project::list_files(&db, p).map_err(|e| e.to_string())? {
            out.push(Candidate {
                path: dn_store::project::file_path(root, &f),
                name: f.name,
                attached: false,
            });
        }
    }
    Ok(out)
}

/// A file name (or the model's guess at one) for a message outside the untrusted block:
/// one line, `"` swapped, delimiters neutralised.
fn shown(name: &str) -> String {
    let flat: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    dn_core::untrusted::neutralise(&flat.replace('"', "'"))
}

fn run(
    state: &AppState,
    project_id: Option<Id>,
    conversation_id: Option<Id>,
    request: &Request,
) -> Result<String, String> {
    let wanted = request.file();
    let shown_wanted = shown(wanted);
    let files = candidates(state, project_id, conversation_id)?;
    let data_files: Vec<String> = files
        .iter()
        .filter(|f| dn_data::tool::reads(&f.name))
        .map(|f| shown(&f.name))
        .collect();
    let matching: Vec<&Candidate> = files
        .iter()
        .filter(|f| f.name.eq_ignore_ascii_case(wanted.trim()))
        .collect();
    let Some(file) = matching.first().copied() else {
        // Removed from the chat (after its Undo time): say so, don't just say it's missing.
        if let (Some(c), Ok(db)) = (conversation_id, state.db())
            && crate::chat_files::removed_names(&db, c)
                .map_err(|e| e.to_string())?
                .iter()
                .any(|n| n.eq_ignore_ascii_case(wanted.trim()))
        {
            return Err(format!("\"{shown_wanted}\" was removed from this chat."));
        }
        return Err(if data_files.is_empty() {
            format!(
                "This chat has no file called \"{shown_wanted}\", and no CSV or spreadsheet files."
            )
        } else {
            format!(
                "This chat has no file called \"{shown_wanted}\". Its data files: {}.",
                data_files.join(", ")
            )
        });
    };
    if !dn_data::tool::reads(&file.name) {
        return Err(format!(
            "\"{}\" isn't a CSV or spreadsheet file, so it has no data to compute with.",
            shown(&file.name)
        ));
    }
    // Said, not chosen silently: an attached file comes before a project file of the same name.
    let note = (matching.len() > 1 && file.attached).then(|| {
        format!(
            "Note: this is the \"{}\" attached to this chat; the project also has a file with that name.\n",
            shown(&file.name)
        )
    });
    let bytes = std::fs::read(&file.path).map_err(|e| {
        tracing::warn!("data tool: a file's copy can't be read: {e}");
        format!("The copy of \"{}\" can't be read.", shown(&file.name))
    })?;
    // The project's definitions apply to its own files, not to a file attached to the chat.
    let definitions = match project_id.filter(|_| !file.attached) {
        Some(p) => {
            let db = state.db().map_err(|e| e.to_string())?;
            dn_data::definitions::store::list(&db, p).map_err(|e| {
                tracing::warn!("data tool: the project's definitions can't be read: {e}");
                "The project's definitions can't be read.".to_string()
            })?
        }
        None => Vec::new(),
    };
    let result = match request {
        Request::Profile(a) => {
            dn_data::tool::run_with(&file.name, &bytes, a.sheet.as_deref(), &definitions)
        }
        Request::Aggregate(a) => {
            dn_data::tool::run_aggregate_with(&file.name, &bytes, a, &definitions)
        }
    };
    // Plain text: dn-runtime quotes every tool result as untrusted when it builds the prompt
    // (ADR-0020 §2.4), so it isn't wrapped twice.
    result.map(|p| format!("{}{}", note.unwrap_or_default(), p.text))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A state with a project and its files folder, holding `files` as (name, content).
    fn state_with(files: &[(&str, &[u8])]) -> (Arc<AppState>, Id, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("dn-data-tool-{}", Id::new()));
        let st = AppState::open_for_tests_with_agent(&dir.join("db.sqlite3")).unwrap();
        let project = {
            let db = st.db().unwrap();
            dn_store::project::create_project(&db, "Shop").unwrap()
        };
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let paths: Vec<std::path::PathBuf> = files
            .iter()
            .map(|(n, c)| {
                let p = src.join(n);
                std::fs::write(&p, c).unwrap();
                p
            })
            .collect();
        crate::projects::add_files(&st, project.id, &paths).unwrap();
        (st, project.id, dir)
    }

    fn call(args: serde_json::Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: TOOL_NAME.into(),
            arguments: args,
        }
    }

    #[test]
    fn a_project_csv_gets_its_fact_sheet_and_other_files_dont() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (st, project, dir) = state_with(&[
            ("sales.csv", b"region,revenue\nNorth,10.50\nSouth,4\n"),
            ("notes.md", b"# Notes"),
        ]);
        let tools = DataTools {
            state: Arc::clone(&st),
            project_id: Some(project),
            conversation_id: None,
        };
        assert_eq!(
            tools.specs().len(),
            2,
            "the default assistant allows data.profile and data.aggregate"
        );
        rt.block_on(async {
            let out = tools
                .execute(&call(serde_json::json!({"file": "SALES.csv"})))
                .await;
            assert!(!out.is_error);
            let dn_core::chat::ContentPart::Text { text } = &out.content[0] else {
                panic!()
            };
            assert!(text.contains("\"revenue\" sum: 14.50"), "{text}");
            // Plain text: the runtime quotes tool results when it builds the prompt.
            assert!(!text.contains("<<<SOURCE"), "{text}");

            let out = tools
                .execute(&call(serde_json::json!({"file": "missing.csv"})))
                .await;
            assert!(out.is_error);
            assert!(format!("{:?}", out.content).contains("Its data files: sales.csv"));

            let out = tools
                .execute(&call(serde_json::json!({"file": "notes.md"})))
                .await;
            assert!(out.is_error);
            assert!(format!("{:?}", out.content).contains("isn't a CSV or spreadsheet"));

            // A path is only ever a name to look up: nothing outside the project is read.
            let out = tools
                .execute(&call(serde_json::json!({"file": "../../etc/passwd"})))
                .await;
            assert!(out.is_error);
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The project's definitions reach both tools for its own files: the fact sheet lists
    /// them and `metric` computes one exactly. Saving is the person's (here, the test's) act
    /// through the store; neither tool writes a definition.
    #[test]
    fn a_projects_definitions_reach_its_data_tools() {
        use dn_data::aggregate::{Filter, FilterOp, Op};
        use dn_data::definitions::{Body, MetricQuery, SetBy, Source, Status, Target, store};
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (st, project, dir) = state_with(&[(
            "orders.csv",
            b"amount,status\n10.50,paid\n4.00,refund\n20.00,paid\n",
        )]);
        {
            let mut db = st.db().unwrap();
            let body = Body {
                name: "Revenue".into(),
                synonyms: vec![],
                description: None,
                target: Target::Metric {
                    file: "orders.csv".into(),
                    query: MetricQuery {
                        op: Op::Sum,
                        measure: Some("amount".into()),
                        filters: vec![Filter {
                            column: "status".into(),
                            op: FilterOp::IsNot,
                            value: "refund".into(),
                        }],
                    },
                },
                status: Status::Confirmed,
                set_by: SetBy::Person,
                set_at_ms: 0,
                source: Source::Added,
            };
            store::add(&mut db, project, &body, dn_store::now_ms()).unwrap();
        }
        let tools = DataTools {
            state: Arc::clone(&st),
            project_id: Some(project),
            conversation_id: None,
        };
        let text = |out: &ToolOutput| match &out.content[0] {
            dn_core::chat::ContentPart::Text { text } => text.clone(),
            _ => panic!(),
        };
        rt.block_on(async {
            let out = tools
                .execute(&call(serde_json::json!({"file": "orders.csv"})))
                .await;
            let t = text(&out);
            assert!(
                t.contains("D1 \"Revenue\" (metric, confirmed): Sum of amount in orders.csv, where status is not refund"),
                "{t}"
            );
            let out = tools
                .execute(&ToolCall {
                    id: "a".into(),
                    name: dn_data::tool::AGGREGATE_TOOL_NAME.into(),
                    arguments: serde_json::json!({"file": "orders.csv", "metric": "revenue"}),
                })
                .await;
            assert!(!out.is_error, "{:?}", out.content);
            assert!(text(&out).contains(": 30.50"), "{}", text(&out));
        });
        // Nothing outside the person's own action wrote a definition.
        assert_eq!(store::list(&st.db().unwrap(), project).unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn data_aggregate_answers_a_filtered_question() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (st, project, dir) = state_with(&[(
            "sales.csv",
            b"region,revenue\nNorth,10.50\nSouth,4\nNorth,2.25\n",
        )]);
        let tools = DataTools {
            state: st,
            project_id: Some(project),
            conversation_id: None,
        };
        assert!(tools.offers(dn_data::tool::AGGREGATE_TOOL_NAME));
        rt.block_on(async {
            let out = tools
                .execute(&ToolCall {
                    id: "c".into(),
                    name: AGGREGATE_TOOL_NAME.into(),
                    arguments: serde_json::json!({"file": "sales.csv", "op": "sum", "measure": "revenue",
                        "filters": [{"column": "region", "op": "is", "value": "north"}]}),
                })
                .await;
            assert!(!out.is_error, "{:?}", out.content);
            let dn_core::chat::ContentPart::Text { text } = &out.content[0] else {
                panic!()
            };
            assert!(text.contains("sum of \"revenue\" where \"region\" is \"north\": 12.75"), "{text}");
            assert!(!text.contains("<<<SOURCE"), "not wrapped here: {text}");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    fn text_of(out: &ToolOutput) -> String {
        match &out.content[0] {
            dn_core::chat::ContentPart::Text { text } => text.clone(),
            _ => panic!(),
        }
    }

    #[test]
    fn a_file_attached_to_a_chat_outside_a_project_is_readable_and_wins_over_a_project_file() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        // A project with sales.csv (revenue 1), and a chat with its own sales.csv (revenue 7).
        let (st, project, dir) = state_with(&[("sales.csv", b"region,revenue\nNorth,1\n")]);
        let conv = st.create_conversation().unwrap();
        let src = dir.join("attached");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("sales.csv"), b"region,revenue\nNorth,7\n").unwrap();
        std::fs::write(src.join("extra.csv"), b"a\n5\n").unwrap();
        let added = crate::chat_files::add(
            &st,
            conv.id,
            &[src.join("sales.csv"), src.join("extra.csv")],
        )
        .unwrap();
        assert_eq!(added.added.len(), 2);
        let call = |file: &str| ToolCall {
            id: "c".into(),
            name: TOOL_NAME.into(),
            arguments: serde_json::json!({"file": file}),
        };
        rt.block_on(async {
            // A chat that isn't in a project reads its own attachment.
            let alone = DataTools {
                state: Arc::clone(&st),
                project_id: None,
                conversation_id: Some(conv.id),
            };
            let out = alone.execute(&call("extra.csv")).await;
            assert!(!out.is_error, "{:?}", out.content);
            assert!(text_of(&out).contains("\"a\" sum: 5"));
            // In a project, the attachment comes first, and the result says so.
            let both = DataTools {
                state: Arc::clone(&st),
                project_id: Some(project),
                conversation_id: Some(conv.id),
            };
            let out = both.execute(&call("sales.csv")).await;
            let t = text_of(&out);
            assert!(t.contains("\"revenue\" sum: 7"), "{t}");
            assert!(
                t.starts_with("Note: this is the \"sales.csv\" attached to this chat"),
                "{t}"
            );
            // Another chat's attachment is out of reach.
            let other = st.create_conversation().unwrap();
            let out = DataTools {
                state: Arc::clone(&st),
                project_id: None,
                conversation_id: Some(other.id),
            }
            .execute(&call("extra.csv"))
            .await;
            assert!(out.is_error);
            // Removed: readable during Undo (a running answer), then "was removed".
            let extra = added
                .added
                .iter()
                .find(|f| f.name == "extra.csv")
                .unwrap()
                .id;
            crate::chat_files::remove(&st, conv.id, extra)
                .unwrap()
                .unwrap();
            assert!(
                !alone.execute(&call("extra.csv")).await.is_error,
                "during Undo"
            );
            st.db()
                .unwrap()
                .execute(
                    "UPDATE app_chat_files SET removed_at = 1 WHERE id = ?1",
                    [extra.to_string()],
                )
                .unwrap();
            let out = alone.execute(&call("extra.csv")).await;
            assert!(out.is_error);
            assert!(
                text_of(&out).contains("\"extra.csv\" was removed from this chat."),
                "{}",
                text_of(&out)
            );
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn another_projects_files_are_out_of_reach() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (st, _shop, dir) = state_with(&[("sales.csv", b"a\n1\n")]);
        let other = {
            let db = st.db().unwrap();
            dn_store::project::create_project(&db, "Other").unwrap()
        };
        let tools = DataTools {
            state: st,
            project_id: Some(other.id),
            conversation_id: None,
        };
        rt.block_on(async {
            let out = tools
                .execute(&call(serde_json::json!({"file": "sales.csv"})))
                .await;
            assert!(out.is_error);
            assert!(format!("{:?}", out.content).contains("no CSV or spreadsheet files"));
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #526: a long data result reaches the model cut, with the rest kept for the chat and
    /// read on with `tool_result_more`; an incognito chat keeps nothing past the run.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_long_data_result_is_cut_and_read_on() {
        use dn_agent::{ToolContext, ToolExecutor};
        use dn_tools::results::{MODEL_CAP, MORE_TOOL};
        let header: Vec<String> = (0..600)
            .map(|i| format!("measurement_column_{i}"))
            .collect();
        let row: Vec<String> = (0..600).map(|i| i.to_string()).collect();
        let csv = format!(
            "{}\n{}\n{}\n",
            header.join(","),
            row.join(","),
            row.join(",")
        );
        let (st, project, dir) = state_with(&[("wide.csv", csv.as_bytes())]);
        let text = |o: &dn_agent::ToolOutput| -> String {
            o.content
                .iter()
                .filter_map(|p| match p {
                    dn_core::chat::ContentPart::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect()
        };
        let tools_for = |conv: Id| crate::artifacts::RunTools {
            base: Arc::clone(&st.tools),
            gate: None,
            artifacts: None,
            contrast: false,
            blocks: false,
            files: None,
            data: Some(DataTools {
                state: Arc::clone(&st),
                project_id: Some(project),
                conversation_id: Some(conv),
            }),
            chats: None,
            recall: None,
            activity: None,
        };
        let ctx = |conv: Id, run: Id, incognito: bool| ToolContext {
            agent_id: "assistant.default".into(),
            caller: "chat.reply".into(),
            conversation_id: Some(conv),
            run_id: run,
            step: 0,
            cancel: Default::default(),
            allowed_tools: vec![],
            incognito,
            origins: Default::default(),
        };
        let more = |r: &str, offset: usize| dn_core::chat::ToolCall {
            id: "c2".into(),
            name: MORE_TOOL.into(),
            arguments: serde_json::json!({"ref": r, "offset": offset}),
        };
        let ref_in = |t: &str| {
            let i = t.find("ref tr_").expect("a ref") + 4;
            t[i..i + 35].to_owned()
        };
        for incognito in [false, true] {
            let conv = {
                let db = st.db().unwrap();
                dn_store::chat::create_conversation_with(&db, "t", Some(project), incognito)
                    .unwrap()
                    .id
            };
            let tools = tools_for(conv);
            let run = Id::new();
            let out = tools
                .execute(
                    &call(serde_json::json!({"file": "wide.csv"})),
                    &ctx(conv, run, incognito),
                )
                .await
                .unwrap();
            let t = text(&out);
            assert!(!out.is_error, "{t}");
            assert!(
                t.contains("more characters: call tool_result_more"),
                "{}",
                t.len()
            );
            let r = ref_in(&t);
            // Read on in a later run of the same chat, or, incognito, only in the same run.
            let later = if incognito { run } else { Id::new() };
            let next = tools
                .execute(&more(&r, MODEL_CAP), &ctx(conv, later, incognito))
                .await
                .unwrap();
            assert!(!next.is_error, "{}", text(&next));
            if incognito {
                tools.run_finished(run);
                let gone = tools
                    .execute(&more(&r, MODEL_CAP), &ctx(conv, run, incognito))
                    .await
                    .unwrap();
                assert!(
                    gone.is_error,
                    "an incognito chat keeps nothing past the run"
                );
            }
            let kept: i64 = st
                .db()
                .unwrap()
                .query_row(
                    "SELECT count(*) FROM tool_result_full WHERE conversation_id = ?1",
                    [conv.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(kept, i64::from(!incognito));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Rows that hold a key-shaped value are caught by the scan the data tools run before
    /// the model sees them; plain rows are not (the ask itself is tested in dn-tools).
    #[test]
    fn the_scan_the_data_tools_use_catches_a_key_in_rows_and_not_plain_rows() {
        // Built at run time, so no secret-shaped text sits in the source.
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let v = |t: String| serde_json::Value::String(t);
        assert!(dn_tools::redact::holds_secret(
            &v(format!("region,{key}\nNorth,10\n")),
            false
        ));
        assert!(!dn_tools::redact::holds_secret(
            &v("region,n\nNorth,10\n".into()),
            false
        ));
    }

    /// A data tool's result that holds a key shows the "Let the result through?" card, never
    /// the rows, and a "no" withholds it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_flagged_data_result_shows_the_card_and_a_no_withholds_it() {
        // Built at run time, so no secret-shaped text sits in the source.
        let key = format!("ghp_{}", "a1B2".repeat(9));
        let csv = format!("region,{key}\nNorth,10\n");
        let (st, project, dir) = state_with(&[("keys.csv", csv.as_bytes())]);
        let tools = DataTools {
            state: Arc::clone(&st),
            project_id: Some(project),
            conversation_id: None,
        };
        let call = call(serde_json::json!({"file": "keys.csv"}));
        let run = tokio::spawn(async move { tools.execute(&call).await });
        let prompt = loop {
            if let Some(p) = st.pending_approvals().into_iter().next() {
                break p;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        };
        assert_eq!(prompt.secret, Some(dn_tools::SecretIn::Result));
        assert!(!serde_json::to_string(&prompt).unwrap().contains(&key));
        st.respond_approval(prompt.request_id, dn_tools::ApprovalDecision::Deny)
            .unwrap();
        let out = run.await.unwrap();
        assert!(out.is_error);
        assert!(!format!("{:?}", out.content).contains(&key));
        std::fs::remove_dir_all(dir).ok();
    }
}
