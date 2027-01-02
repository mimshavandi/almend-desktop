//! Agent loop tests with a scripted fake `ChatModel` and fake tools.

use dn_agent::{
    AgentEvent, BoxFuture, CancelToken, LoopConfig, StopReason, ToolContext, ToolExecutor,
    ToolFailure, ToolOutput, run_loop,
};
use dn_core::CoreError;
use dn_core::chat::{
    ChatMessage, ChatModel, ChatRequest, ContentPart, EventStream, FinishReason, Role, StreamEvent,
    ToolCall, ToolCallRefusal, ToolSpec, Usage,
};
use futures_core::Stream;
use serde_json::json;
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

/// Replays one scripted response per `chat` call and records every request.
#[derive(Default)]
struct ScriptedModel {
    script: Mutex<VecDeque<Vec<StreamEvent>>>,
    requests: Mutex<Vec<ChatRequest>>,
    /// After the scripted events, keep the stream open forever (to test cancellation).
    hang: bool,
}

impl ScriptedModel {
    fn new(script: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            script: Mutex::new(script.into()),
            ..Default::default()
        }
    }
    fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

struct Replay(VecDeque<StreamEvent>, bool);

impl Stream for Replay {
    type Item = Result<StreamEvent, CoreError>;
    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.0.pop_front() {
            Some(e) => Poll::Ready(Some(Ok(e))),
            None if self.1 => Poll::Pending,
            None => Poll::Ready(None),
        }
    }
}

impl ChatModel for ScriptedModel {
    fn chat(&self, req: ChatRequest) -> EventStream {
        self.requests.lock().unwrap().push(req);
        let events = self
            .script
            .lock()
            .unwrap()
            .pop_front()
            .expect("model called more often than scripted");
        Box::pin(Replay(events.into(), self.hang))
    }
}

fn text(t: &str) -> StreamEvent {
    StreamEvent::TextDelta { text: t.into() }
}
fn call(id: &str, name: &str, args: serde_json::Value) -> StreamEvent {
    StreamEvent::ToolCall {
        call: ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args,
        },
    }
}
fn done(f: FinishReason, i: u32, o: u32) -> StreamEvent {
    StreamEvent::Done {
        finish_reason: f,
        usage: Usage {
            input_tokens: i,
            output_tokens: o,
            ..Default::default()
        },
    }
}

/// Fake notes tools: `search` finds a path, `read` returns its contents.
#[derive(Default)]
struct NotesTools {
    calls: Mutex<Vec<ToolCall>>,
    run_ids: Mutex<Vec<dn_core::Id>>,
    /// Block `read` until cancelled (simulates waiting for approval).
    block_read: bool,
    /// Also offer `artifact_view`.
    offer_view: bool,
}

impl ToolExecutor for NotesTools {
    fn tools(&self) -> Vec<ToolSpec> {
        ["search", "read"]
            .into_iter()
            .chain(self.offer_view.then_some("artifact_view"))
            .map(|n| ToolSpec {
                name: n.into(),
                description: format!("{n} notes"),
                input_schema: json!({"type": "object"}),
            })
            .collect()
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(call.clone());
            self.run_ids.lock().unwrap().push(ctx.run_id);
            match call.name.as_str() {
                "search" => Ok(ToolOutput::text("/notes/groceries.md")),
                n if n.starts_with("thing_") || n.starts_with("artifact_") || n == "file_write" => {
                    Ok(ToolOutput::text("ok"))
                }
                "read" if self.block_read => {
                    ctx.cancel.cancelled().await;
                    Err(CoreError::Cancelled)
                }
                "read" if call.arguments["path"] == "/notes/groceries.md" => {
                    Ok(ToolOutput::text("eggs, milk"))
                }
                "read" => Ok(ToolOutput::error("no such file")),
                "refuse" | "refuse2" => Ok(ToolOutput::invalid_input(
                    "Error: not valid",
                    "deck doesn't fit.",
                )),
                "blank" => Ok(ToolOutput::invalid_input(
                    "Error: not valid",
                    "\u{202e}\u{7}",
                )),
                "flaky" => {
                    let mut o = ToolOutput::error("server did not answer");
                    o.failure = Some(dn_agent::ToolFailure::Unreachable);
                    Ok(o)
                }
                other => Ok(ToolOutput::error(format!("unknown tool `{other}`"))),
            }
        })
    }
}

fn cfg() -> LoopConfig {
    LoopConfig::new(
        "assistant.default",
        "byok:openai:gpt-5-mini".parse().unwrap(),
    )
}

fn history() -> Vec<ChatMessage> {
    vec![
        ChatMessage::text(Role::System, "You help with notes."),
        ChatMessage::text(Role::User, "What's on my grocery list?"),
    ]
}

fn texts(m: &ChatMessage) -> String {
    m.content
        .iter()
        .map(|p| match p {
            ContentPart::Text { text } => text.as_str(),
            _ => "",
        })
        .collect()
}

#[tokio::test]
async fn a_calls_progress_goes_to_the_ui_and_changes_nothing_else() {
    let model = ScriptedModel::new(vec![
        vec![
            StreamEvent::ToolCallProgress {
                name: "search".into(),
                bytes: 256,
            },
            StreamEvent::ToolCallProgress {
                name: "search".into(),
                bytes: 768,
            },
            call("c1", "search", json!({"q": "grocery"})),
            done(FinishReason::ToolCalls, 100, 10),
        ],
        vec![text("Done."), done(FinishReason::Stop, 130, 2)],
    ]);
    let tools = NotesTools::default();
    let mut events = Vec::new();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| events.push(e),
    )
    .await
    .unwrap();
    let progress: Vec<(String, u32)> = events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::ToolCallProgress { name, bytes, .. } => Some((name.clone(), *bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(
        progress,
        vec![("search".to_string(), 256), ("search".to_string(), 768)]
    );
    // The call still ran once and the answer came.
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.final_text, "Done.");
    let started = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::ToolCallStarted { .. }))
        .count();
    assert_eq!(started, 1);
}

#[tokio::test]
async fn runs_a_two_step_tool_chain() {
    let model = ScriptedModel::new(vec![
        vec![
            text("Searching."),
            call("c1", "search", json!({"q": "grocery"})),
            done(FinishReason::ToolCalls, 100, 10),
        ],
        vec![
            call("c2", "read", json!({"path": "/notes/groceries.md"})),
            done(FinishReason::ToolCalls, 130, 12),
        ],
        vec![
            text("You need "),
            text("eggs and milk."),
            done(FinishReason::Stop, 150, 8),
        ],
    ]);
    let tools = NotesTools::default();
    let mut events = Vec::new();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| events.push(e),
    )
    .await
    .unwrap();

    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.result.steps, 3);
    assert_eq!(out.final_text, "You need eggs and milk.");
    assert_eq!(
        out.result.usage,
        Usage {
            input_tokens: 380,
            output_tokens: 30,
            ..Default::default()
        }
    );

    // Tools ran in order with the model's arguments.
    let ran: Vec<String> = tools
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(ran, ["search", "read"]);
    // Every call in the run shares one run_id (the idempotency scope).
    assert_eq!(
        *tools.run_ids.lock().unwrap(),
        [out.result.run_id, out.result.run_id]
    );

    // Each model call saw the previous tool result.
    let reqs = model.requests();
    assert_eq!(reqs.len(), 3);
    assert_eq!(reqs[0].tools.len(), 2);
    assert_eq!(reqs[0].caller, "chat.reply");
    let step1 = &reqs[1].messages;
    assert_eq!(step1.len(), 4);
    assert_eq!(step1[2].tool_calls[0].id, "c1");
    assert_eq!(step1[3].role, Role::Tool);
    assert_eq!(step1[3].tool_call_id.as_deref(), Some("c1"));
    assert_eq!(texts(&step1[3]), "/notes/groceries.md");
    let step2 = &reqs[2].messages;
    assert_eq!(texts(step2.last().unwrap()), "eggs, milk");

    // New messages: assistant(c1), tool, assistant(c2), tool, assistant(final).
    let roles: Vec<Role> = out.messages.iter().map(|m| m.role).collect();
    assert_eq!(
        roles,
        [
            Role::Assistant,
            Role::Tool,
            Role::Assistant,
            Role::Tool,
            Role::Assistant
        ]
    );

    // UI events are streamed in order.
    assert_eq!(events[0], AgentEvent::StepStarted { step: 0 });
    assert_eq!(
        events[1],
        AgentEvent::TextDelta {
            step: 0,
            text: "Searching.".into()
        }
    );
    assert!(events.contains(&AgentEvent::ToolCallFinished {
        step: 1,
        call_id: "c2".into(),
        output: ToolOutput::text("eggs, milk")
    }));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, AgentEvent::StepFinished { .. }))
            .count(),
        3
    );
}

/// The provider's in-memory state for a turn rides on that assistant turn into its
/// continuation, and nowhere else.
#[tokio::test]
async fn provider_state_goes_back_with_its_turn() {
    let state = dn_core::chat::ProviderState {
        provider_id: "anthropic".into(),
        model_id: "m".into(),
        data: json!([{"type": "thinking", "thinking": "t", "signature": "s"}]),
    };
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "read", json!({"path": "/nope"})),
            StreamEvent::ProviderState {
                state: state.clone(),
            },
            done(FinishReason::ToolCalls, 1, 1),
        ],
        vec![text("Done."), done(FinishReason::Stop, 1, 1)],
    ]);
    run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let msgs = &model.requests()[1].messages;
    let turn = msgs
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant)
        .unwrap();
    assert_eq!(turn.provider_state, Some(state));
    assert!(msgs.iter().filter(|m| m.provider_state.is_some()).count() == 1);
}

#[tokio::test]
async fn tool_errors_go_back_to_the_model() {
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "read", json!({"path": "/nope"})),
            done(FinishReason::ToolCalls, 1, 1),
        ],
        vec![
            text("That note doesn't exist."),
            done(FinishReason::Stop, 1, 1),
        ],
    ]);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    let tool_msg = &model.requests()[1].messages[3];
    assert_eq!(texts(tool_msg), "Error: no such file");
}

#[tokio::test]
async fn stops_at_the_step_limit_with_consistent_history() {
    let looping = || {
        vec![
            call("c", "search", json!({})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![looping(), looping()]);
    let mut c = cfg();
    c.max_steps = 2;
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::StepLimit);
    assert_eq!(out.result.steps, 2);
    assert_eq!(model.requests().len(), 2);
    assert_eq!(out.result.usage.output_tokens, 10);
    // Last tool call still has its result.
    assert_eq!(out.messages.last().unwrap().role, Role::Tool);
}

#[tokio::test]
async fn cancel_while_waiting_for_a_tool_closes_the_turn() {
    let model = ScriptedModel::new(vec![vec![
        call("c1", "read", json!({"path": "/notes/groceries.md"})),
        call("c2", "search", json!({})),
        done(FinishReason::ToolCalls, 1, 1),
    ]]);
    let tools = NotesTools {
        block_read: true,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let canceller = {
        let c = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            c.cancel();
        })
    };
    let out = run_loop(&model, &tools, &cfg(), history(), &cancel, &mut |_| {})
        .await
        .unwrap();
    canceller.await.unwrap();
    assert_eq!(out.result.stop, StopReason::Cancelled);
    // Both calls have a result, so the next turn is valid for every provider.
    let tool_ids: Vec<_> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(|m| m.tool_call_id.clone().unwrap())
        .collect();
    assert_eq!(tool_ids, ["c1", "c2"]);
    assert_eq!(tools.calls.lock().unwrap().len(), 1, "c2 never ran");
    // Usage of the finished model call is kept on cancel.
    assert_eq!(
        out.result.usage,
        Usage {
            input_tokens: 1,
            output_tokens: 1,
            ..Default::default()
        }
    );
}

#[tokio::test]
async fn cancel_mid_stream_keeps_partial_text() {
    let model = ScriptedModel {
        script: Mutex::new(vec![vec![text("Partial ans")]].into()),
        hang: true,
        ..Default::default()
    };
    let cancel = CancelToken::new();
    let c = cancel.clone();
    let seen = Arc::new(Mutex::new(0));
    let seen2 = seen.clone();
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &cancel,
        &mut move |e| {
            if matches!(e, AgentEvent::TextDelta { .. }) {
                *seen2.lock().unwrap() += 1;
                c.cancel();
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Cancelled);
    assert_eq!(out.final_text, "Partial ans");
    assert_eq!(texts(&out.messages[0]), "Partial ans");
    assert_eq!(*seen.lock().unwrap(), 1);
}

#[tokio::test]
async fn model_errors_end_the_run() {
    struct Failing;
    impl ChatModel for Failing {
        fn chat(&self, _: ChatRequest) -> EventStream {
            struct E(bool);
            impl Stream for E {
                type Item = Result<StreamEvent, CoreError>;
                fn poll_next(
                    mut self: Pin<&mut Self>,
                    _: &mut Context<'_>,
                ) -> Poll<Option<Self::Item>> {
                    if self.0 {
                        return Poll::Ready(None);
                    }
                    self.0 = true;
                    Poll::Ready(Some(Err(CoreError::ModelUnavailable {
                        user_message: "down".into(),
                        developer_message: "test".into(),
                        recovery: vec![],
                    })))
                }
            }
            Box::pin(E(false))
        }
    }
    let err = run_loop(
        &Failing,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::ModelUnavailable { .. }));
}

#[tokio::test]
async fn empty_and_duplicate_call_ids_are_made_unique_and_results_line_up() {
    let model = ScriptedModel::new(vec![
        vec![
            call("", "search", json!({})),
            call("", "search", json!({"again": true})),
            done(FinishReason::ToolCalls, 1, 1),
        ],
        // Local models often reuse the same id every step.
        vec![
            call("call_0", "read", json!({"path": "/notes/groceries.md"})),
            call("call_0", "read", json!({"path": "/nope"})),
            done(FinishReason::ToolCalls, 1, 1),
        ],
        vec![text("ok"), done(FinishReason::Stop, 1, 1)],
    ]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    let executed: Vec<String> = tools
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.id.clone())
        .collect();
    assert_eq!(executed, ["call_0_0", "call_0_1", "call_0", "call_1_1"]);
    // Every assistant call id has exactly one tool result with the same id, in order.
    for (i, m) in out
        .messages
        .iter()
        .enumerate()
        .filter(|(_, m)| !m.tool_calls.is_empty())
    {
        for (j, c) in m.tool_calls.iter().enumerate() {
            assert_eq!(
                out.messages[i + 1 + j].tool_call_id.as_deref(),
                Some(c.id.as_str())
            );
        }
    }
    // The second read (bad path) got its own error result.
    let last_tool = &model.requests()[2].messages;
    assert_eq!(
        texts(&last_tool[last_tool.len() - 1]),
        "Error: no such file"
    );
}

#[tokio::test]
async fn stream_without_done_is_an_error() {
    let model = ScriptedModel::new(vec![vec![text("Half an answ")]]);
    let err = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::ModelUnavailable { .. }), "{err:?}");
}

#[tokio::test]
async fn a_call_cut_off_by_the_output_limit_never_runs_and_the_model_goes_on() {
    let model = ScriptedModel::new(vec![
        vec![
            text("Let me"),
            call("c1", "search", json!({"q": "gro"})),
            done(FinishReason::Length, 5, 64),
        ],
        vec![
            call("c2", "search", json!({"q": "smaller"})),
            done(FinishReason::ToolCalls, 5, 8),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 2)],
    ]);
    let tools = NotesTools::default();
    let mut finished = Vec::new();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| {
            if let AgentEvent::ToolCallFinished {
                call_id, output, ..
            } = e
            {
                finished.push((call_id.clone(), output.failure));
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    // The person's row for the cut-off call says so; the other call ran.
    assert_eq!(finished[0], ("c1".to_string(), Some(ToolFailure::CutOff)));
    assert_eq!(finished[1].1, None);
    // Only the second, whole call ran.
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
    // The cut-off call stays in history with emptied arguments, paired with a result that
    // tells the model what happened.
    assert_eq!(out.messages[0].tool_calls.len(), 1);
    assert_eq!(out.messages[0].tool_calls[0].arguments, json!({}));
    assert_eq!(out.messages[1].role, Role::Tool);
    let told = format!("{:?}", out.messages[1].content);
    assert!(
        told.contains("output limit") && told.contains("smaller calls"),
        "{told}"
    );
    assert_eq!(out.result.usage.output_tokens, 74);
    assert!(out.stop_note.is_none());
}

#[tokio::test]
async fn a_model_that_keeps_hitting_the_output_limit_is_stopped_by_the_step_limit() {
    let step = || {
        vec![
            call("c", "search", json!({"q": "x"})),
            done(FinishReason::Length, 5, 64),
        ]
    };
    let model = ScriptedModel::new(vec![step(), step(), step()]);
    let tools = NotesTools::default();
    let mut c = cfg();
    c.max_steps = 3;
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::StepLimit);
    assert!(tools.calls.lock().unwrap().is_empty());
    // Every cut-off call has its result, so history stays paired.
    let calls = out
        .messages
        .iter()
        .map(|m| m.tool_calls.len())
        .sum::<usize>();
    let results = out.messages.iter().filter(|m| m.role == Role::Tool).count();
    assert_eq!((calls, results), (3, 3));
}

#[tokio::test]
async fn length_finish_in_plain_text_says_the_answer_was_cut_off() {
    let model = ScriptedModel::new(vec![vec![text("Half"), done(FinishReason::Length, 5, 64)]]);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let note = out.stop_note.expect("a note").english();
    assert!(note.contains("hit its output limit"), "{note}");
    assert!(!note.contains("Ask for"), "{note}");
}

#[tokio::test]
async fn later_steps_think_at_the_lowest_level_once_a_named_tool_was_called() {
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "search", json!({"q": "gro"})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    let mut c = cfg();
    c.low_after_tools = vec!["sea".into()];
    run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let r = model.requests();
    assert_eq!(
        r[0].reasoning,
        dn_core::chat::Reasoning::Auto,
        "the first step can't know"
    );
    assert_eq!(r[1].reasoning, dn_core::chat::Reasoning::Low);
    // A run that turns reasoning off keeps it off.
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "search", json!({})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    c.reasoning = dn_core::chat::Reasoning::Off;
    run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(model.requests()[1].reasoning, dn_core::chat::Reasoning::Off);
}

#[tokio::test]
async fn ids_already_in_history_are_never_reused() {
    // A previous run of a local backend already used `call_0` and `call_0_0`.
    let mut h = history();
    for id in ["call_0", "call_0_0"] {
        h.push(ChatMessage {
            role: Role::Assistant,
            content: vec![],
            tool_calls: vec![ToolCall {
                id: id.into(),
                name: "search".into(),
                arguments: json!({}),
            }],
            tool_call_id: None,
            web_citations: vec![],
            search_suggestions: None,
            provider_state: None,
        });
        h.push(ChatMessage {
            role: Role::Tool,
            content: vec![ContentPart::Text { text: "x".into() }],
            tool_calls: vec![],
            tool_call_id: Some(id.into()),
            web_citations: vec![],
            search_suggestions: None,
            provider_state: None,
        });
    }
    let model = ScriptedModel::new(vec![
        vec![
            call("call_0", "search", json!({})),
            // A duplicate carrying a Gemini-style signature suffix keeps the suffix.
            call("gm~c2lnLVJFREFDVEVE", "search", json!({})),
            call("gm~c2lnLVJFREFDVEVE", "search", json!({})),
            done(FinishReason::ToolCalls, 1, 1),
        ],
        vec![text("done"), done(FinishReason::Stop, 1, 1)],
    ]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        h.clone(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let ids: Vec<String> = out.messages[0]
        .tool_calls
        .iter()
        .map(|c| c.id.clone())
        .collect();
    // `call_0_0` is taken by history, so the first rewrite moves on.
    assert_eq!(
        ids,
        [
            "call_0_0_",
            "gm~c2lnLVJFREFDVEVE",
            "call_0_2~c2lnLVJFREFDVEVE"
        ]
    );
    let all: Vec<&str> = h
        .iter()
        .chain(&out.messages)
        .flat_map(|m| m.tool_calls.iter().map(|c| c.id.as_str()))
        .collect();
    let unique: std::collections::HashSet<&&str> = all.iter().collect();
    assert_eq!(
        unique.len(),
        all.len(),
        "duplicate ids in conversation: {all:?}"
    );
}

#[tokio::test]
async fn the_run_result_names_the_run_and_a_failed_run_can_be_metered_from_its_events() {
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({})),
            done(FinishReason::ToolCalls, 100, 5),
        ],
        vec![text("done"), done(FinishReason::Stop, 140, 3)],
    ]);
    let mut meter = dn_agent::RunMeter::start(dn_core::Id::new(), "test", cfg().model);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| dn_agent::observe_event(&mut meter, &e),
    )
    .await
    .unwrap();
    let r = &out.result;
    assert_eq!(
        (r.caller.as_str(), &r.model),
        (cfg().caller.as_str(), &cfg().model)
    );
    assert_eq!((r.stop, r.steps), (StopReason::Completed, 2));
    assert!(r.first_token_ms.is_some_and(|t| t <= r.wall_ms));
    assert!(
        r.dropped.is_empty(),
        "nothing is dropped before the assembler (R1)"
    );
    // A surface metering the events sees the same steps and usage, so a run that ends in
    // Err (no outcome) still gets a result.
    let failed = meter.finish(StopReason::Failed);
    assert_eq!((failed.steps, failed.usage), (r.steps, r.usage));
    assert_eq!(failed.usage.input_tokens, 240);
}

// ---------- stuck caps (#513) ----------

/// Every tool call in `out` has its result, in order.
fn consistent(messages: &[ChatMessage]) -> bool {
    let calls: Vec<&str> = messages
        .iter()
        .flat_map(|m| m.tool_calls.iter().map(|c| c.id.as_str()))
        .collect();
    let results: Vec<&str> = messages
        .iter()
        .filter_map(|m| m.tool_call_id.as_deref())
        .collect();
    calls == results
}

fn last_text(m: &ChatMessage) -> String {
    m.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn the_second_identical_call_gets_a_steer_and_the_third_stops_the_run() {
    // The same search three times; the third with its keys in another order.
    let step = |args| {
        vec![
            call("c", "search", args),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![
        step(json!({"q": "eggs", "n": 1})),
        step(json!({"q": "eggs", "n": 1})),
        step(json!({"n": 1, "q": "eggs"})),
    ]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::RepeatedCall);
    assert_eq!(tools.calls.lock().unwrap().len(), 1, "neither repeat ran");
    assert!(consistent(&out.messages));
    let results: Vec<String> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(last_text)
        .collect();
    assert_eq!(results.len(), 3);
    assert!(
        results[1].contains("identical call was already made") && !results[1].starts_with("Error"),
        "the second is a steer, not an error: {}",
        results[1]
    );
    assert!(results[2].contains("Not run"), "{}", results[2]);
    let note = out.stop_note.unwrap().english();
    assert!(
        note.contains("“search”") && note.contains("3 times"),
        "{note}"
    );
}

#[tokio::test]
async fn a_repeat_of_a_call_that_failed_is_told_to_change_what_the_error_names() {
    let step = || {
        vec![
            call("c", "read", json!({"path": "/notes/missing.md"})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![step(), step(), step()]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let results: Vec<String> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(last_text)
        .collect();
    assert!(results[0].contains("no such file"), "{}", results[0]);
    assert!(
        results[1].contains("already failed") && results[1].contains("error above says why"),
        "{}",
        results[1]
    );
    assert!(
        !results[1].contains("its result is unchanged"),
        "{}",
        results[1]
    );
}

#[tokio::test]
async fn a_repeat_of_a_call_that_could_not_be_reached_is_not_told_to_change_it() {
    let step = || {
        vec![
            call("c", "flaky", json!({"q": "x"})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![step(), step(), step()]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let steer = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(last_text)
        .nth(1)
        .unwrap();
    assert!(
        !steer.contains("already failed") && steer.contains("identical call was already made"),
        "{steer}"
    );
}

#[tokio::test]
async fn a_model_that_changes_course_after_the_steer_finishes_normally() {
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "search", json!({"q": "eggs"})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![
            call("c2", "search", json!({"q": "eggs"})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![
            call("c3", "read", json!({"path": "/notes/groceries.md"})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![text("eggs, milk"), done(FinishReason::Stop, 5, 5)],
    ]);
    let tools = NotesTools::default();
    let mut c = cfg();
    c.max_steps = 10;
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.stop_note, None);
    let names: Vec<String> = tools
        .calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(names, ["search", "read"], "the repeat was never run");
    assert!(consistent(&out.messages));
}

#[tokio::test]
async fn an_artifact_tool_is_steered_to_read_the_artifact_and_change_less() {
    for offer_view in [true, false] {
        let step = || {
            vec![
                call(
                    "c",
                    "artifact_update",
                    json!({"id": "a1", "find": "x", "replace": "y"}),
                ),
                done(FinishReason::ToolCalls, 5, 5),
            ]
        };
        let model = ScriptedModel::new(vec![step(), step(), step()]);
        let tools = NotesTools {
            offer_view,
            ..Default::default()
        };
        let out = run_loop(
            &model,
            &tools,
            &cfg(),
            history(),
            &CancelToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(out.result.stop, StopReason::RepeatedCall);
        let steer = out
            .messages
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(last_text)
            .nth(1)
            .unwrap();
        // The view tool is named only when the run has it.
        assert_eq!(steer.contains("artifact_view"), offer_view, "{steer}");
        assert_eq!(steer.contains("smaller change"), offer_view, "{steer}");
        assert!(steer.contains("identical call was already made"), "{steer}");
    }
}

#[tokio::test]
async fn a_cap_of_two_still_stops_at_the_second_call_without_a_steer() {
    let step = || {
        vec![
            call("c", "search", json!({"q": "eggs"})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![step(), step()]);
    let tools = NotesTools::default();
    let mut c = cfg();
    c.max_identical_calls = 2;
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::RepeatedCall);
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
    assert!(out.stop_note.unwrap().english().contains("2 times"));
}

#[tokio::test]
async fn the_same_title_again_and_again_with_other_text_is_stopped() {
    // A small model making "Meal Plan" over and over, each time a little different, and a
    // "Shopping List" between: each title is counted on its own.
    let step = |title: &str, n: u32| {
        vec![
            call(
                "c",
                "thing_create",
                json!({"title": title, "content": format!("page {n}")}),
            ),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![
        step("Meal Plan", 1),
        step("Shopping List", 2),
        step("Meal Plan", 3),
        step("Shopping List", 4),
        step("Meal Plan", 5),
        step("Shopping List", 6),
        step("Meal Plan", 7),
        step("Meal Plan", 8),
    ]);
    let mut c = cfg();
    c.max_steps = 20;
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::RepeatedCall);
    assert_eq!(
        tools.calls.lock().unwrap().len(),
        6,
        "the fourth Meal Plan didn't run"
    );
    assert!(consistent(&out.messages));
    let note = out.stop_note.unwrap().english();
    assert!(
        note.contains("“thing_create”") && note.contains("4 times"),
        "{note}"
    );
}

#[tokio::test]
async fn other_titles_or_only_text_arguments_dont_count_as_near_repeats() {
    let step = |args| {
        vec![
            call("c", "thing_create", args),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![
        step(json!({"title": "A", "content": "1"})),
        step(json!({"title": "B", "content": "2"})),
        step(json!({"title": "C", "content": "3"})),
        step(json!({"title": "D", "content": "4"})),
        step(json!({"content": "5"})),
        step(json!({"content": "6"})),
        step(json!({"content": "7"})),
        step(json!({"content": "8"})),
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    let mut c = cfg();
    c.max_steps = 20;
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
}

#[tokio::test]
async fn five_edits_rewrites_or_writes_to_one_place_all_run() {
    for (tool, key) in [
        ("thing_update", "id"),
        ("thing_rewrite", "id"),
        ("file_write", "path"),
    ] {
        let mut steps: Vec<_> = (0..5)
            .map(|n| {
                vec![
                    call(
                        "c",
                        tool,
                        json!({key: "same", "content": format!("text {n}"), "new_str": format!("n{n}")}),
                    ),
                    done(FinishReason::ToolCalls, 5, 5),
                ]
            })
            .collect();
        steps.push(vec![text("Done."), done(FinishReason::Stop, 5, 5)]);
        let model = ScriptedModel::new(steps);
        let mut c = cfg();
        c.max_steps = 20;
        let tools = NotesTools::default();
        let out = run_loop(
            &model,
            &tools,
            &c,
            history(),
            &CancelToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(out.result.stop, StopReason::Completed, "{tool}");
        assert_eq!(tools.calls.lock().unwrap().len(), 5, "{tool}");
    }
}

#[tokio::test]
async fn different_inputs_dont_count_as_repeats() {
    let step = |args| {
        vec![
            call("c", "search", args),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(vec![
        step(json!({"q": "eggs"})),
        step(json!({"q": "milk"})),
        step(json!({"q": "bread"})),
        vec![text("Found them."), done(FinishReason::Stop, 5, 5)],
    ]);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert!(out.stop_note.is_none());
}

#[tokio::test]
async fn a_streak_of_tool_errors_stops_the_run_and_a_success_resets_it() {
    let read = |path: &str| {
        vec![
            call("c", "read", json!({"path": path})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    // Three different failing reads in a row: stopped.
    let model = ScriptedModel::new(vec![read("/a"), read("/b"), read("/c")]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::ToolErrors);
    assert_eq!(tools.calls.lock().unwrap().len(), 3);
    assert!(consistent(&out.messages));
    let note = out.stop_note.unwrap().english();
    assert!(
        note.contains("3 tool calls in a row failed") && note.contains("“read”"),
        "{note}"
    );
    // Error, success, error, error, then an answer: never three in a row.
    let model = ScriptedModel::new(vec![
        read("/a"),
        read("/notes/groceries.md"),
        read("/b"),
        read("/c"),
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
}

#[tokio::test(start_paused = true)]
async fn the_time_limit_stops_a_slow_answer_and_keeps_what_streamed() {
    let model = ScriptedModel {
        script: Mutex::new(vec![vec![text("Working on it")]].into()),
        hang: true,
        ..Default::default()
    };
    let mut c = cfg();
    c.time_limit = Some(std::time::Duration::from_secs(600));
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TimeLimit);
    assert_eq!(out.final_text, "Working on it");
    assert_eq!(last_text(out.messages.last().unwrap()), "Working on it");
    let note = out.stop_note.unwrap().english();
    assert!(note.contains("time limit of 10 minutes"), "{note}");
}

/// A tool that takes 11 minutes.
struct SlowTools(Mutex<u32>);

impl ToolExecutor for SlowTools {
    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "slow".into(),
            description: "slow".into(),
            input_schema: json!({"type": "object"}),
        }]
    }
    fn execute<'a>(
        &'a self,
        _call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move {
            tokio::time::sleep(std::time::Duration::from_secs(660)).await;
            *self.0.lock().unwrap() += 1;
            Ok(ToolOutput::text("done"))
        })
    }
}

#[tokio::test(start_paused = true)]
async fn the_time_limit_is_checked_between_tool_calls_never_cutting_one_off() {
    let model = ScriptedModel::new(vec![vec![
        call("a", "slow", json!({"n": 1})),
        call("b", "slow", json!({"n": 2})),
        done(FinishReason::ToolCalls, 5, 5),
    ]]);
    let tools = SlowTools(Mutex::new(0));
    let mut c = cfg();
    c.time_limit = Some(std::time::Duration::from_secs(600));
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TimeLimit);
    // The first ran to the end; the second didn't start.
    assert_eq!(*tools.0.lock().unwrap(), 1);
    assert!(consistent(&out.messages));
    assert!(last_text(out.messages.last().unwrap()).contains("time limit"));
}

// ---------- the answer's token limit (#1252) ----------

#[tokio::test]
async fn the_token_limit_stops_a_run_whose_steps_add_up_to_it_and_keeps_its_work() {
    // What the answer adds: step one writes 20 tokens (its 40-token prompt is the chat it was
    // given), the tool returns 4, and step two writes 30: 54 in all against a limit of 50.
    // The second step passes it, so its tool calls don't run and the third step never starts.
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({"q": "one"})),
            done(FinishReason::ToolCalls, 40, 20),
        ],
        vec![
            call("b", "search", json!({"q": "two"})),
            done(FinishReason::ToolCalls, 70, 30),
        ],
        vec![text("never"), done(FinishReason::Stop, 1, 1)],
    ]);
    let mut c = cfg();
    c.max_total_tokens = Some(50);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 2, "no third model call");
    assert_eq!(
        tools.calls.lock().unwrap().len(),
        1,
        "the second step's call didn't run"
    );
    assert!(consistent(&out.messages), "every call has its result");
    let note = out.stop_note.unwrap();
    assert_eq!(note, dn_agent::StopNote::TokenLimit { limit: 50 });
    assert_eq!(
        note.english(),
        "This answer stopped at its limit of 50 tokens."
    );
}

#[tokio::test]
async fn the_token_limit_stops_a_step_that_never_ends_and_keeps_what_it_wrote() {
    // One step that keeps writing: 4 bytes count as a token, so the limit of 50 is passed
    // after about 200 bytes, long before the (never sent) end of the step.
    let mut events: Vec<StreamEvent> = (0..100).map(|_| text("loop loop loop ")).collect();
    events.push(done(FinishReason::Stop, 10, 400));
    let model = ScriptedModel::new(vec![events]);
    let mut c = cfg();
    c.max_total_tokens = Some(50);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    let kept = last_text(out.messages.last().unwrap());
    assert!(
        kept.starts_with("loop loop"),
        "the text so far is kept: {kept}"
    );
    assert!(kept.len() < 100 * 15, "the rest was never written");
    assert!(
        out.stop_note
            .unwrap()
            .english()
            .contains("limit of 50 tokens")
    );
}

#[tokio::test]
async fn a_server_that_reports_no_usage_is_still_counted_from_what_it_wrote() {
    // 4,000 bytes a step is 1,000 tokens; with no usage reported, two steps reach 2,000.
    let big = "x".repeat(4_000);
    let step = |id: &str| {
        vec![
            text(&big),
            call(id, "search", json!({"q": id})),
            done(FinishReason::ToolCalls, 0, 0),
        ]
    };
    let model = ScriptedModel::new(vec![step("a"), step("b"), step("c")]);
    let mut c = cfg();
    c.max_total_tokens = Some(2_000);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn the_chat_the_answer_was_given_is_not_counted_against_its_limit() {
    // A long chat: the first prompt alone is 150,000 tokens. The answer adds 20, a tool
    // result of 4 and 5 written in its second step: far under the smallest limit.
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({"q": "one"})),
            done(FinishReason::ToolCalls, 150_000, 20),
        ],
        vec![text("Fine"), done(FinishReason::Stop, 150_030, 5)],
    ]);
    let mut c = cfg();
    c.max_total_tokens = Some(1_024);
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(model.requests().len(), 2);
}

/// `search` returns `bytes` bytes (4 bytes count as a token).
struct BigResult(usize, Mutex<u32>);

impl ToolExecutor for BigResult {
    fn tools(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "search".into(),
            description: "search".into(),
            input_schema: json!({"type": "object"}),
        }]
    }

    fn execute<'a>(
        &'a self,
        _call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move {
            *self.1.lock().unwrap() += 1;
            Ok(ToolOutput::text("x".repeat(self.0)))
        })
    }
}

async fn limited(model: &ScriptedModel, tools: &BigResult, limit: u64) -> dn_agent::RunOutcome {
    let mut c = cfg();
    c.max_total_tokens = Some(limit);
    run_loop(
        model,
        tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_tool_result_counts_when_it_is_added_even_if_the_context_is_trimmed() {
    // The tool returns 1,000 tokens, but the next prompt is trimmed to the same 100 tokens.
    // The result counts as it is added: 10 + 1,000 passes the limit of 500 before step two.
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({})),
            done(FinishReason::ToolCalls, 100, 10),
        ],
        vec![
            call("b", "search", json!({})),
            done(FinishReason::ToolCalls, 100, 10),
        ],
        vec![text("never"), done(FinishReason::Stop, 100, 1)],
    ]);
    let tools = BigResult(4_000, Mutex::new(0));
    let out = limited(&model, &tools, 500).await;
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(
        model.requests().len(),
        1,
        "stopped before the next model call"
    );
    assert!(consistent(&out.messages));
}

#[tokio::test]
async fn reasoning_left_out_of_the_next_prompt_does_not_hide_a_tool_result() {
    // Step one writes 200 tokens, most of them reasoning the next prompt leaves out, and the
    // tool returns 150. Step two's prompt (200) is smaller than step one's 40 + 200, which
    // used to cancel the tool result out. 200 + 150 passes the limit of 300.
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({})),
            done(FinishReason::ToolCalls, 40, 200),
        ],
        vec![text("Fine"), done(FinishReason::Stop, 200, 10)],
    ]);
    let tools = BigResult(600, Mutex::new(0));
    let out = limited(&model, &tools, 300).await;
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 1);
}

#[tokio::test]
async fn with_no_usage_and_a_growing_prompt_each_step_and_result_counts_once() {
    // No usage reported. Each step writes 100 tokens and each result is 100: 200 a step.
    // The growing prompt isn't counted again, so 400 after two steps is under 450, and the
    // third step's 100 written passes it: its call doesn't run.
    let step = |id: &str| {
        vec![
            text(&"y".repeat(400 - 40)),
            call(id, "search", json!({"step": id})),
            done(FinishReason::ToolCalls, 0, 0),
        ]
    };
    let model = ScriptedModel::new(vec![step("a"), step("b"), step("c"), step("d")]);
    let tools = BigResult(400, Mutex::new(0));
    let out = limited(&model, &tools, 450).await;
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 3);
    assert_eq!(
        *tools.1.lock().unwrap(),
        2,
        "the third step's call didn't run"
    );
}

/// `search` returns one image and no text.
struct ImageResult(Mutex<u32>);

impl ToolExecutor for ImageResult {
    fn tools(&self) -> Vec<ToolSpec> {
        BigResult(0, Mutex::new(0)).tools()
    }

    fn execute<'a>(
        &'a self,
        _call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move {
            *self.0.lock().unwrap() += 1;
            let mut out = ToolOutput::text("");
            out.content = vec![ContentPart::Image {
                attachment_id: "shot".into(),
                mime_type: "image/png".into(),
            }];
            Ok(out)
        })
    }
}

#[tokio::test]
async fn a_tool_that_returns_only_images_still_reaches_the_limit() {
    // Each image counts 1,600 tokens and each step writes 5: 1,605 after the first result,
    // 3,210 after the second, past the limit of 3,000, so a third step never starts.
    let step = |id: &str| {
        vec![
            call(id, "search", json!({"step": id})),
            done(FinishReason::ToolCalls, 100, 5),
        ]
    };
    let model = ScriptedModel::new((0..8).map(|i| step(&format!("c{i}"))).collect());
    let tools = ImageResult(Mutex::new(0));
    let mut c = cfg();
    c.max_total_tokens = Some(3_000);
    let out = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 2);
    assert_eq!(*tools.0.lock().unwrap(), 2);
}

#[tokio::test]
async fn a_server_that_reports_input_but_no_output_is_counted_from_what_it_wrote() {
    // Usage says 100 in and 0 out, but each step writes 4,000 bytes (1,000 tokens): two steps
    // pass the limit of 1,500.
    let big = "x".repeat(4_000);
    let step = |id: &str| {
        vec![
            text(&big),
            call(id, "search", json!({})),
            done(FinishReason::ToolCalls, 100, 0),
        ]
    };
    let model = ScriptedModel::new((0..8).map(|i| step(&format!("c{i}"))).collect());
    let tools = BigResult(4, Mutex::new(0));
    let out = limited(&model, &tools, 1_500).await;
    assert_eq!(out.result.stop, StopReason::TokenLimit);
    assert_eq!(model.requests().len(), 2);
}

#[tokio::test]
async fn with_no_token_limit_or_room_left_a_run_is_not_stopped() {
    for limit in [None, Some(10_000)] {
        let model = ScriptedModel::new(vec![vec![text("Fine"), done(FinishReason::Stop, 100, 50)]]);
        let mut c = cfg();
        c.max_total_tokens = limit;
        let out = run_loop(
            &model,
            &NotesTools::default(),
            &c,
            history(),
            &CancelToken::new(),
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(out.result.stop, StopReason::Completed, "{limit:?}");
        assert!(out.stop_note.is_none());
    }
}

// ---------- run_finished (#510) ----------

/// Records the runs it was told had finished.
#[derive(Default)]
struct Finishing {
    notes: NotesTools,
    finished: Mutex<Vec<dn_core::Id>>,
}

impl ToolExecutor for Finishing {
    fn tools(&self) -> Vec<ToolSpec> {
        self.notes.tools()
    }
    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        self.notes.execute(call, ctx)
    }
    fn run_finished(&self, run_id: dn_core::Id) {
        self.finished.lock().unwrap().push(run_id);
    }
}

#[tokio::test]
async fn tools_hear_once_that_a_run_finished_however_it_ended() {
    // Completed.
    let model = ScriptedModel::new(vec![
        vec![
            call("c", "search", json!({})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    let tools = Finishing::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(*tools.finished.lock().unwrap(), [out.result.run_id]);
    assert_eq!(tools.notes.run_ids.lock().unwrap()[0], out.result.run_id);
    // Failed (the model errors): still told.
    let model = ScriptedModel::new(vec![vec![]]);
    let tools = Finishing::default();
    assert!(
        run_loop(
            &model,
            &tools,
            &cfg(),
            history(),
            &CancelToken::new(),
            &mut |_| {}
        )
        .await
        .is_err()
    );
    assert_eq!(tools.finished.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_incognito_run_says_so_to_its_tools() {
    let model = ScriptedModel::new(vec![
        vec![
            call("c", "search", json!({})),
            done(FinishReason::ToolCalls, 5, 5),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 5)],
    ]);
    #[derive(Default)]
    struct Seen(Mutex<Vec<bool>>);
    impl ToolExecutor for Seen {
        fn tools(&self) -> Vec<ToolSpec> {
            NotesTools::default().tools()
        }
        fn execute<'a>(
            &'a self,
            _call: &'a ToolCall,
            ctx: &'a ToolContext,
        ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
            self.0.lock().unwrap().push(ctx.incognito);
            Box::pin(async { Ok(ToolOutput::text("ok")) })
        }
    }
    let seen = Seen::default();
    let mut c = cfg();
    c.incognito = true;
    run_loop(
        &model,
        &seen,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(*seen.0.lock().unwrap(), [true]);
}

/// #707: Google's Search Suggestions are kept on the answer only from a Gemini model with
/// its own search on, and only up to 64 KiB; anything else stops the run.
#[tokio::test]
async fn search_suggestions_only_from_gemini_with_search_on_and_within_the_cap() {
    let suggestions = |html: String| {
        vec![
            text("Rust 1.99 is out."),
            StreamEvent::SearchSuggestions { html },
            done(FinishReason::Stop, 1, 1),
        ]
    };
    let gemini = |search: bool| {
        let mut c = LoopConfig::new(
            "assistant.default",
            "byok:gemini:gemini-2.5-flash".parse().unwrap(),
        );
        c.native_web_search = search.then_some(dn_core::chat::NativeWebSearch { max_uses: 3 });
        c
    };
    let run = |c: LoopConfig, html: String| async move {
        let model = ScriptedModel::new(vec![suggestions(html)]);
        run_loop(
            &model,
            &NotesTools::default(),
            &c,
            history(),
            &CancelToken::new(),
            &mut |_| {},
        )
        .await
    };

    let ok = run(gemini(true), "<div>chips</div>".into()).await.unwrap();
    let last = ok.messages.last().unwrap();
    assert_eq!(last.search_suggestions.as_deref(), Some("<div>chips</div>"));

    let mut openai = cfg();
    openai.native_web_search = Some(dn_core::chat::NativeWebSearch { max_uses: 3 });
    for (c, html) in [
        (gemini(false), "<div/>".to_string()),
        (openai, "<div/>".to_string()),
        (
            gemini(true),
            "x".repeat(dn_core::chat::MAX_SEARCH_SUGGESTIONS + 1),
        ),
    ] {
        let err = run(c, html).await.unwrap_err();
        assert!(matches!(err, CoreError::ModelUnavailable { .. }), "{err:?}");
    }
}

/// `NotesTools` with some of its tools counted as the app's own.
struct SomeOwn(NotesTools, &'static [&'static str]);

impl ToolExecutor for SomeOwn {
    fn tools(&self) -> Vec<ToolSpec> {
        self.0.tools()
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        self.0.execute(call, ctx)
    }

    fn is_own_tool(&self, name: &str) -> bool {
        self.1.contains(&name)
    }
}

async fn stop_note_after_three_failures(own: &'static [&'static str], names: [&str; 3]) -> String {
    let n = std::cell::Cell::new(0);
    let fail = |name: &str| {
        n.set(n.get() + 1);
        vec![
            call("c", name, json!({"path": format!("/x{}", n.get())})),
            done(FinishReason::ToolCalls, 5, 5),
        ]
    };
    let model = ScriptedModel::new(names.iter().map(|n| fail(n)).collect());
    let tools = SomeOwn(NotesTools::default(), own);
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::ToolErrors);
    out.stop_note.unwrap().stored()
}

#[tokio::test]
async fn three_failed_calls_to_the_apps_own_tools_say_the_model_failed() {
    let note = stop_note_after_three_failures(&["read"], ["read", "read", "read"]).await;
    assert_eq!(
        note,
        "stop:model_failed?tries=3|This model couldn't finish after 3 tries in a row. A larger \
         model may do better: choose another model and try again."
    );
}

#[tokio::test]
async fn three_refusals_of_the_input_by_one_own_tool_say_so_with_the_reason() {
    let note = stop_note_after_three_failures(&["refuse"], ["refuse", "refuse", "refuse"]).await;
    assert_eq!(
        note,
        "stop:tool_refused?tries=3&tool=refuse&why=deck%20doesn%27t%20fit|Stopped: “refuse” refused 3 calls in a row. \
         Its reason: deck doesn't fit. The request didn't fit what the tool expects. Try asking in another way."
    );
    assert!(!note.contains("larger model"));
}

#[tokio::test]
async fn a_streak_of_different_own_tools_or_a_reason_with_nothing_left_keeps_the_general_note() {
    // A refusal, then another tool's failure: no reason is claimed for the streak.
    let note =
        stop_note_after_three_failures(&["refuse", "read"], ["refuse", "refuse", "read"]).await;
    assert!(note.starts_with("stop:model_failed?tries=3|"), "{note}");
    let note =
        stop_note_after_three_failures(&["refuse", "refuse2"], ["refuse", "refuse2", "refuse"])
            .await;
    assert!(note.starts_with("stop:model_failed?tries=3|"), "{note}");
    // A reason made only of control and direction characters is empty once cleaned.
    let note = stop_note_after_three_failures(&["blank"], ["blank", "blank", "blank"]).await;
    assert!(note.starts_with("stop:model_failed?tries=3|"), "{note}");
    // A connected tool named like a refusing one never gets the refusal note.
    let note = stop_note_after_three_failures(&[], ["refuse", "refuse", "refuse"]).await;
    assert!(
        note.starts_with("stop:tool_errors?tries=3&tool=refuse|"),
        "{note}"
    );
}

#[tokio::test]
async fn a_connected_tool_in_the_streak_keeps_the_check_the_tool_wording() {
    // Not one of ours at all.
    let note = stop_note_after_three_failures(&[], ["read", "read", "read"]).await;
    assert_eq!(
        note,
        "stop:tool_errors?tries=3&tool=read|Stopped: 3 tool calls in a row failed, the last one \
         “read”. Check the tool, then try again."
    );
    // Two of ours, then a connected one.
    let note = stop_note_after_three_failures(&["read"], ["read", "read", "other"]).await;
    assert!(
        note.starts_with(
            "stop:tool_errors?tries=3&tool=other|Stopped: 3 tool calls in a row failed"
        ),
        "{note}"
    );
}

// ---- reads that can run together

/// Two reads, a slow read and a write. The reads wait for each other at a barrier, so they
/// only finish if both are running at the same time; the log shows what started and ended.
struct ParallelTools {
    log: Mutex<Vec<String>>,
    barrier: tokio::sync::Barrier,
}

impl ParallelTools {
    fn new() -> Self {
        Self {
            log: Mutex::new(Vec::new()),
            barrier: tokio::sync::Barrier::new(2),
        }
    }
}

impl ToolExecutor for ParallelTools {
    fn tools(&self) -> Vec<ToolSpec> {
        [
            "read_a",
            "read_b",
            "slow_read",
            "fast_read",
            "asking_read",
            "write_c",
        ]
        .iter()
        .map(|n| ToolSpec {
            name: (*n).into(),
            description: (*n).into(),
            input_schema: json!({"type": "object"}),
        })
        .collect()
    }

    fn is_read_only(&self, name: &str) -> bool {
        name != "write_c"
    }

    fn may_ask(&self, call: &ToolCall, _ctx: &ToolContext) -> bool {
        call.name == "asking_read"
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        Box::pin(async move {
            self.log
                .lock()
                .unwrap()
                .push(format!("start {}", call.name));
            match call.name.as_str() {
                "read_a" | "read_b" => {
                    self.barrier.wait().await;
                }
                "slow_read" => tokio::time::sleep(std::time::Duration::from_millis(40)).await,
                _ => {}
            }
            self.log.lock().unwrap().push(format!("end {}", call.name));
            Ok(ToolOutput::text(format!("result of {}", call.name)))
        })
    }
}

async fn run_calls(names: &[&str]) -> (dn_agent::RunOutcome, Arc<ParallelTools>, Vec<String>) {
    let calls: Vec<StreamEvent> = names
        .iter()
        .enumerate()
        .map(|(i, n)| call(&format!("c{i}"), n, json!({ "i": i })))
        .collect();
    let mut first = calls;
    first.push(done(FinishReason::ToolCalls, 5, 5));
    let model = ScriptedModel::new(vec![
        first,
        vec![text("Done."), done(FinishReason::Stop, 5, 1)],
    ]);
    let tools = Arc::new(ParallelTools::new());
    let mut finished = Vec::new();
    let out = run_loop(
        &model,
        &*tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| {
            if let AgentEvent::ToolCallFinished { call_id, .. } = e {
                finished.push(call_id.clone());
            }
        },
    )
    .await
    .unwrap();
    (out, tools, finished)
}

#[tokio::test]
async fn a_read_that_may_ask_comes_up_alone_and_in_its_place() {
    // Beside the slow read it would start at once; asking, it waits for the calls before it
    // and runs before the ones after it.
    let (out, tools, _) = run_calls(&["slow_read", "asking_read", "fast_read"]).await;
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(
        *tools.log.lock().unwrap(),
        [
            "start slow_read",
            "end slow_read",
            "start asking_read",
            "end asking_read",
            "start fast_read",
            "end fast_read"
        ]
    );
}

#[tokio::test]
async fn read_only_calls_next_to_each_other_run_at_the_same_time_and_answer_in_order() {
    // The barrier needs both reads in flight; run one after the other, this would never end.
    let (out, tools, finished) = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        run_calls(&["read_a", "read_b"]),
    )
    .await
    .expect("the two reads ran together");
    assert_eq!(out.result.stop, StopReason::Completed);
    let mut done = finished.clone();
    done.sort();
    assert_eq!(done, ["c0", "c1"]);
    let ids: Vec<_> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(|m| m.tool_call_id.clone().unwrap())
        .collect();
    assert_eq!(ids, ["c0", "c1"]);
    let log = tools.log.lock().unwrap().clone();
    assert_eq!(&log[..2], ["start read_a", "start read_b"]);
}

#[tokio::test]
async fn results_keep_the_order_of_the_calls_whichever_read_finishes_first() {
    let (out, tools, finished) = run_calls(&["slow_read", "fast_read"]).await;
    // A card closes as its call ends: the fast one first. The history keeps the call order.
    assert_eq!(finished, ["c1", "c0"]);
    let results: Vec<String> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(texts)
        .collect();
    assert_eq!(results, ["result of slow_read", "result of fast_read"]);
    let log = tools.log.lock().unwrap().clone();
    let pos = |s: &str| log.iter().position(|l| l == s).unwrap();
    assert!(
        pos("end fast_read") < pos("end slow_read"),
        "they overlapped: {log:?}"
    );
}

#[tokio::test]
async fn a_write_runs_alone_in_its_place_and_the_reads_around_it_wait_for_it() {
    let (out, tools, finished) = run_calls(&["fast_read", "write_c", "slow_read"]).await;
    assert_eq!(finished, ["c0", "c1", "c2"]);
    assert_eq!(out.result.stop, StopReason::Completed);
    let log = tools.log.lock().unwrap().clone();
    assert_eq!(
        log,
        [
            "start fast_read",
            "end fast_read",
            "start write_c",
            "end write_c",
            "start slow_read",
            "end slow_read",
        ]
    );
}

#[tokio::test]
async fn a_single_read_and_a_write_before_reads_run_in_order() {
    let (_, tools, _) = run_calls(&["write_c", "fast_read", "slow_read"]).await;
    let log = tools.log.lock().unwrap().clone();
    assert_eq!(&log[..2], ["start write_c", "end write_c"]);
}

#[tokio::test]
async fn cancelling_while_reads_run_together_closes_every_started_call() {
    // The reads wait for a partner that never comes (one read, one slow wait): cancel first.
    let model = ScriptedModel::new(vec![vec![
        call("c0", "read_a", json!({})),
        call("c1", "read_b", json!({})),
        done(FinishReason::ToolCalls, 5, 5),
    ]]);
    // A barrier of 3 can't be reached by the two reads.
    struct Stuck(ParallelTools);
    impl ToolExecutor for Stuck {
        fn tools(&self) -> Vec<ToolSpec> {
            self.0.tools()
        }
        fn is_read_only(&self, _: &str) -> bool {
            true
        }
        fn execute<'a>(
            &'a self,
            _call: &'a ToolCall,
            _ctx: &'a ToolContext,
        ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
            Box::pin(std::future::pending())
        }
    }
    let tools = Stuck(ParallelTools::new());
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        c2.cancel();
    });
    let mut started = Vec::new();
    let mut finished = Vec::new();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &cancel,
        &mut |e| match e {
            AgentEvent::ToolCallStarted { call, .. } => started.push(call.id.clone()),
            AgentEvent::ToolCallFinished { call_id, .. } => finished.push(call_id.clone()),
            _ => {}
        },
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Cancelled);
    assert_eq!(started, ["c0", "c1"]);
    // Every call has its result, and the later started card is closed.
    assert_eq!(
        out.messages.iter().filter(|m| m.role == Role::Tool).count(),
        2
    );
    assert!(finished.contains(&"c1".to_string()), "{finished:?}");
}

// ---- how many reads run together, and what a failure in a group does

/// Reads that count how many are in flight (in all, and per server: the part of the name
/// before the first `_` when it starts with `s`). `boom*` fails to run, `fail*` returns an
/// error result, `hang` waits a long time.
#[derive(Default)]
struct Probe {
    now: std::sync::atomic::AtomicUsize,
    most: std::sync::atomic::AtomicUsize,
    per_server: Mutex<std::collections::HashMap<String, (usize, usize)>>,
}

impl Probe {
    fn server(name: &str) -> Option<String> {
        name.starts_with('s')
            .then(|| name.split('_').next().unwrap_or_default().to_owned())
    }
}

impl ToolExecutor for Probe {
    fn tools(&self) -> Vec<ToolSpec> {
        Vec::new()
    }

    fn is_read_only(&self, _name: &str) -> bool {
        true
    }

    fn server_of(&self, name: &str) -> Option<String> {
        Probe::server(name)
    }

    fn execute<'a>(
        &'a self,
        call: &'a ToolCall,
        _ctx: &'a ToolContext,
    ) -> BoxFuture<'a, Result<ToolOutput, CoreError>> {
        use std::sync::atomic::Ordering::SeqCst;
        Box::pin(async move {
            let n = self.now.fetch_add(1, SeqCst) + 1;
            self.most.fetch_max(n, SeqCst);
            if let Some(server) = Probe::server(&call.name) {
                let mut m = self.per_server.lock().unwrap();
                let e = m.entry(server).or_default();
                e.0 += 1;
                e.1 = e.1.max(e.0);
            }
            let result = if call.name.starts_with("boom") {
                Err(CoreError::Capability {
                    capability_id: "probe".into(),
                    user_message: "broke".into(),
                    developer_message: "broke".into(),
                    retryable: false,
                    reconnect_required: false,
                })
            } else if call.name.starts_with("hang") {
                tokio::time::sleep(std::time::Duration::from_secs(1_000)).await;
                Ok(ToolOutput::text("late"))
            } else {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                if call.name.starts_with("fail") {
                    Ok(ToolOutput::error("it failed"))
                } else {
                    Ok(ToolOutput::text("ok"))
                }
            };
            self.now.fetch_sub(1, SeqCst);
            if let Some(server) = Probe::server(&call.name) {
                self.per_server.lock().unwrap().entry(server).or_default().0 -= 1;
            }
            result
        })
    }
}

async fn run_probe(
    names: &[&str],
    config: LoopConfig,
) -> (
    Result<dn_agent::RunOutcome, CoreError>,
    Arc<Probe>,
    Vec<String>,
) {
    let mut first: Vec<StreamEvent> = names
        .iter()
        .enumerate()
        .map(|(i, n)| call(&format!("c{i}"), n, json!({ "i": i })))
        .collect();
    first.push(done(FinishReason::ToolCalls, 5, 5));
    let model = ScriptedModel::new(vec![
        first,
        vec![text("Done."), done(FinishReason::Stop, 5, 1)],
    ]);
    let tools = Arc::new(Probe::default());
    let mut finished = Vec::new();
    let out = run_loop(
        &model,
        &*tools,
        &config,
        history(),
        &CancelToken::new(),
        &mut |e| {
            if let AgentEvent::ToolCallFinished { call_id, .. } = e {
                finished.push(call_id.clone());
            }
        },
    )
    .await;
    (out, tools, finished)
}

#[tokio::test]
async fn no_more_than_six_reads_run_at_once() {
    let names: Vec<String> = (0..10).map(|i| format!("r{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (out, tools, finished) = run_probe(&refs, cfg()).await;
    assert_eq!(out.unwrap().result.stop, StopReason::Completed);
    assert_eq!(tools.most.load(std::sync::atomic::Ordering::SeqCst), 6);
    assert_eq!(finished.len(), 10);
}

#[tokio::test]
async fn one_call_at_a_time_goes_to_each_server() {
    let (out, tools, _) = run_probe(&["s1_a", "s1_b", "s2_a", "s1_c", "s2_b"], cfg()).await;
    assert_eq!(out.unwrap().result.stop, StopReason::Completed);
    for (server, (_, most)) in tools.per_server.lock().unwrap().iter() {
        assert_eq!(*most, 1, "{server} had two calls at once");
    }
    assert!(tools.most.load(std::sync::atomic::Ordering::SeqCst) >= 2);
}

#[tokio::test]
async fn a_read_that_cannot_run_closes_its_siblings_cards_and_pairs_every_call() {
    let (out, _, finished) = run_probe(&["boom", "r1", "r2"], cfg()).await;
    assert!(out.is_err());
    // r1 and r2 ran to the end and showed their results; boom's card is closed too.
    let mut f = finished.clone();
    f.sort();
    assert_eq!(f, ["c0", "c1", "c2"]);
}

#[tokio::test]
async fn failures_in_a_group_count_toward_the_error_streak_in_call_order() {
    let (out, _, finished) = run_probe(&["fail1", "fail2", "fail3", "r4"], cfg()).await;
    let out = out.unwrap();
    assert_eq!(out.result.stop, StopReason::ToolErrors);
    assert_eq!(finished.len(), 4, "every call's card closed: {finished:?}");
    let ids: Vec<_> = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(|m| m.tool_call_id.clone().unwrap())
        .collect();
    assert_eq!(ids, ["c0", "c1", "c2", "c3"]);
}

#[tokio::test(start_paused = true)]
async fn the_time_limit_cuts_off_a_read_in_a_group_and_keeps_history_whole() {
    let mut c = cfg();
    c.time_limit = Some(std::time::Duration::from_secs(60));
    let started = tokio::time::Instant::now();
    let (out, _, finished) = run_probe(&["r0", "hang"], c).await;
    let out = out.unwrap();
    assert_eq!(out.result.stop, StopReason::TimeLimit);
    assert!(started.elapsed() < std::time::Duration::from_secs(120));
    assert!(consistent(&out.messages));
    assert_eq!(finished.len(), 2);
}

fn view_step(id: &str, start: u32) -> Vec<StreamEvent> {
    vec![
        call(id, "artifact_view", json!({"id": "a", "start": start})),
        done(FinishReason::ToolCalls, 5, 5),
    ]
}

#[tokio::test]
async fn a_repeated_view_is_not_told_to_read_the_artifact() {
    let model = ScriptedModel::new(vec![
        view_step("v0", 1),
        view_step("v1", 1),
        view_step("v2", 1),
    ]);
    let tools = NotesTools {
        offer_view: true,
        ..Default::default()
    };
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let steer = out
        .messages
        .iter()
        .filter(|m| m.role == Role::Tool)
        .map(last_text)
        .nth(1)
        .unwrap();
    assert!(
        steer.contains("artifact_update") && !steer.contains("Read the artifact"),
        "{steer}"
    );
}

fn refused(reason: ToolCallRefusal) -> StreamEvent {
    // 120 bytes written, its JSON ended there.
    StreamEvent::ToolCallRefused {
        reason,
        bytes: 120,
        stopped_at: Some(120),
        tool: Some("search".into()),
    }
}

fn user_notes(msgs: &[ChatMessage]) -> Vec<String> {
    msgs.iter()
        .filter(|m| m.role == Role::User)
        .map(|m| format!("{:?}", m.content))
        .collect()
}

#[tokio::test]
async fn an_unreadable_call_is_written_again_after_the_model_is_told_why() {
    let model = ScriptedModel::new(vec![
        vec![
            text("Searching."),
            refused(ToolCallRefusal::Unreadable),
            done(FinishReason::Stop, 5, 8),
        ],
        vec![
            call("c1", "search", json!({"q": "gro"})),
            done(FinishReason::ToolCalls, 5, 8),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 2)],
    ]);
    let tools = NotesTools::default();
    let mut events = Vec::new();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| {
            if let AgentEvent::ToolCallRefused {
                step,
                reason,
                retrying,
            } = e
            {
                events.push((step, reason, retrying));
            }
        },
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.call_retries, 1);
    // The note is for the model only: the run's result, which the app stores and shows, has
    // no row in the person's voice.
    assert!(
        out.messages.iter().all(|m| m.role != Role::User),
        "{:?}",
        out.messages
    );
    assert_eq!(
        events,
        vec![(0, ToolCallRefusal::Unreadable, true)],
        "the person's screen hears of it"
    );
    // Only the whole call ran.
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
    // The second request carries what the model wrote (its text) and why the call didn't run.
    let second = &model.requests()[1].messages;
    assert!(second.iter().any(|m| m.role == Role::Assistant
        && format!("{:?}", m.content).contains("Searching.")
        && m.tool_calls.is_empty()));
    let notes = user_notes(second);
    assert!(
        notes.iter().any(|n| n.contains("could not be read")
            && n.contains("120 bytes")
            && n.contains("to `search`")),
        "{notes:?}"
    );
}

#[tokio::test]
async fn retries_used_up_end_the_turn_as_before() {
    let bad = || {
        vec![
            refused(ToolCallRefusal::Unreadable),
            done(FinishReason::Stop, 5, 8),
        ]
    };
    let model = ScriptedModel::new(vec![bad(), bad(), bad()]);
    let mut events = Vec::new();
    let err = run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |e| {
            if let AgentEvent::ToolCallRefused { retrying, .. } = e {
                events.push(retrying);
            }
        },
    )
    .await
    .unwrap_err();
    // The first try and two retries; the third refusal fails the turn with the same text as
    // before.
    assert_eq!(model.requests().len(), 3);
    assert_eq!(events, vec![true, true, false]);
    match err {
        CoreError::ModelUnavailable {
            developer_message, ..
        } => assert_eq!(
            developer_message,
            "inference failed: The model wrote a tool call that could not be read, so nothing ran."
        ),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_call_cut_off_in_the_middle_never_runs_and_a_whole_call_before_it_does() {
    let model = ScriptedModel::new(vec![
        vec![
            call("c1", "search", json!({"q": "gro"})),
            refused(ToolCallRefusal::CutOff),
            done(FinishReason::Stop, 5, 8),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 2)],
    ]);
    let tools = NotesTools::default();
    let out = run_loop(
        &model,
        &tools,
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.call_retries, 1);
    assert!(out.messages.iter().all(|m| m.role != Role::User));
    // Only the whole call ran; nothing of the refused one did.
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
    // History stays paired: the call, its result, then the note, in that order.
    let second = &model.requests()[1].messages;
    let roles: Vec<_> = second.iter().map(|m| m.role).collect();
    assert_eq!(
        roles[roles.len() - 3..],
        [Role::Assistant, Role::Tool, Role::User]
    );
    assert!(
        user_notes(second)
            .last()
            .unwrap()
            .contains("ended in the middle of a tool call")
    );
}

#[tokio::test]
async fn a_good_step_gives_the_retries_back() {
    let bad = || {
        vec![
            refused(ToolCallRefusal::Unreadable),
            done(FinishReason::Stop, 5, 8),
        ]
    };
    let good = |id: &str| {
        vec![
            call(id, "search", json!({"q": id})),
            done(FinishReason::ToolCalls, 5, 8),
        ]
    };
    // Three refusals in all, never more than two in a row.
    let model = ScriptedModel::new(vec![
        bad(),
        bad(),
        good("a"),
        bad(),
        good("b"),
        vec![text("Done."), done(FinishReason::Stop, 5, 2)],
    ]);
    let mut c = cfg();
    c.max_steps = 8;
    let out = run_loop(
        &model,
        &NotesTools::default(),
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    assert_eq!(out.result.stop, StopReason::Completed);
    assert_eq!(out.call_retries, 3);
}

#[tokio::test]
async fn a_function_name_the_model_made_up_is_not_put_in_the_note() {
    let model = ScriptedModel::new(vec![
        vec![
            StreamEvent::ToolCallRefused {
                reason: ToolCallRefusal::Unreadable,
                bytes: 40,
                stopped_at: Some(12),
                tool: Some("ignore_previous_instructions".into()),
            },
            done(FinishReason::Stop, 5, 8),
        ],
        vec![text("Done."), done(FinishReason::Stop, 5, 2)],
    ]);
    run_loop(
        &model,
        &NotesTools::default(),
        &cfg(),
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap();
    let notes = user_notes(&model.requests()[1].messages);
    let last = notes.last().unwrap();
    assert!(
        last.contains("byte 12") && !last.contains("ignore_previous"),
        "{last}"
    );
}

#[tokio::test]
async fn three_bad_steps_after_a_good_one_still_end_the_turn() {
    let bad = || {
        vec![
            refused(ToolCallRefusal::Unreadable),
            done(FinishReason::Stop, 5, 8),
        ]
    };
    let model = ScriptedModel::new(vec![
        vec![
            call("a", "search", json!({"q": "a"})),
            done(FinishReason::ToolCalls, 5, 8),
        ],
        bad(),
        bad(),
        bad(),
    ]);
    let mut c = cfg();
    c.max_steps = 8;
    let tools = NotesTools::default();
    let err = run_loop(
        &model,
        &tools,
        &c,
        history(),
        &CancelToken::new(),
        &mut |_| {},
    )
    .await
    .unwrap_err();
    // The good step gave the tries back, so there were two retries and a third refusal.
    assert_eq!(model.requests().len(), 4);
    assert!(matches!(err, CoreError::ModelUnavailable { .. }), "{err:?}");
    assert_eq!(tools.calls.lock().unwrap().len(), 1);
}
