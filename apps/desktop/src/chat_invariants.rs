//! What the app stores for a turn, whatever the model did (#1938).
//!
//! `dn eval` runs the agent loop; the app runs it through `chat::send`, which writes the rows
//! the person sees. A bug in that layer (a note stored as a message in the person's voice,
//! #1936) is invisible to the eval. Here each scripted model behaviour goes through the real
//! `send` on a headless `AppState`, and the same checks run on the stored conversation:
//! the person's rows are exactly what they typed, nothing is left streaming, and the answer
//! and its run record agree on how the turn ended. `assert_sound` is the part a run with a
//! real model can reuse.

use crate::chat::{ChatEvent, send, stop};
use crate::state::AppState;
use dn_core::chat::{
    ChatModel, ChatRequest, EventStream, FinishReason, LimitSource, ModelLimits, Role, StreamEvent,
    ToolCall, Usage,
};
use dn_core::run::StopReason;
use dn_core::{CoreError, Id};
use dn_store::chat::{self as store, MessageStatus};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Item = Result<StreamEvent, CoreError>;

/// The model call number `n` (from 0) answers with `steps[n]`; the last one repeats.
struct Scripted {
    steps: Vec<Vec<StreamEvent>>,
    fail_after: Option<&'static str>,
    calls: AtomicUsize,
}

struct Items(VecDeque<Item>);
impl futures_core::Stream for Items {
    type Item = Item;
    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        _: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Item>> {
        std::task::Poll::Ready(self.0.pop_front())
    }
}

impl ChatModel for Scripted {
    fn limits<'a>(
        &'a self,
        _model: &'a dn_core::model::ModelRef,
    ) -> dn_core::chat::BoxFuture<'a, ModelLimits> {
        Box::pin(async { ModelLimits::known(32_768, LimitSource::Provider) })
    }
    fn chat(&self, _: ChatRequest) -> EventStream {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        let step = &self.steps[n.min(self.steps.len() - 1)];
        let mut items: VecDeque<Item> = step.iter().cloned().map(Ok).collect();
        if let Some(text) = self.fail_after {
            items.clear();
            items.push_back(Ok(StreamEvent::TextDelta { text: text.into() }));
            items.push_back(Err(CoreError::ModelUnavailable {
                user_message: "The model stopped.".into(),
                developer_message: "test".into(),
                recovery: vec![],
            }));
        }
        Box::pin(Items(items))
    }
}

fn text(t: &str) -> StreamEvent {
    StreamEvent::TextDelta { text: t.into() }
}

fn done(reason: FinishReason) -> StreamEvent {
    StreamEvent::Done {
        finish_reason: reason,
        usage: Usage::default(),
    }
}

/// One tool the scripted model can call: it answers "42".
struct Echo;
impl dn_agent::ToolExecutor for Echo {
    fn tools(&self) -> Vec<dn_core::chat::ToolSpec> {
        vec![dn_core::chat::ToolSpec {
            name: "calc".into(),
            description: "Calculates".into(),
            input_schema: serde_json::json!({ "type": "object" }),
        }]
    }
    fn execute<'a>(
        &'a self,
        _call: &'a ToolCall,
        _ctx: &'a dn_agent::ToolContext,
    ) -> dn_agent::BoxFuture<'a, Result<dn_agent::ToolOutput, CoreError>> {
        Box::pin(async { Ok(dn_agent::ToolOutput::text("42")) })
    }
}

fn app(model: Arc<dyn ChatModel>) -> Arc<AppState> {
    let mut models = crate::models::ModelRegistry::default();
    models.register("local:script".parse().unwrap(), model);
    let mut s = AppState::in_memory().unwrap();
    s.models = models;
    s.tools = Arc::new(Echo) as Arc<dyn dn_agent::ToolExecutor>;
    let st = Arc::new(s);
    let mut settings = crate::settings::Settings::default();
    settings.slots.insert("chat".into(), "local:script".into());
    st.save_settings(&settings).unwrap();
    st
}

fn scripted(steps: Vec<Vec<StreamEvent>>) -> Arc<Scripted> {
    Arc::new(Scripted {
        steps,
        fail_after: None,
        calls: AtomicUsize::new(0),
    })
}

/// Sends `typed` and waits until the turn is over: the answer stored, the chat released and
/// the closing event sent.
async fn turn(st: &Arc<AppState>, conv: Id, typed: &str) -> Vec<ChatEvent> {
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = Arc::clone(&events);
    send(st, conv, typed.into(), move |e| e2.lock().unwrap().push(e)).unwrap();
    wait_over(st, conv, &events).await;
    events.lock().unwrap().clone()
}

async fn wait_over(st: &AppState, conv: Id, events: &Arc<Mutex<Vec<ChatEvent>>>) {
    for _ in 0..4000 {
        let closed = events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ChatEvent::Done { .. } | ChatEvent::Error { .. }));
        if closed && !st.is_generating(conv) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the turn did not finish");
}

/// The rules every stored turn must keep. `typed`: what the person wrote, in order. `ended`:
/// how the last answer ended, as its row and its run record say.
pub fn assert_sound(st: &AppState, conv: Id, typed: &[&str], ended: (MessageStatus, StopReason)) {
    let db = st.db().unwrap();
    let rows = store::list_messages(&db, conv).unwrap();
    let said: Vec<String> = rows
        .iter()
        .filter(|m| m.role == Role::User)
        .map(|m| m.text())
        .collect();
    assert_eq!(
        said, typed,
        "rows in the person's voice are exactly what they typed"
    );
    assert!(
        rows.iter().all(|m| m.status != MessageStatus::Streaming),
        "nothing is left streaming"
    );
    assert_eq!(rows.first().map(|m| m.role), Some(Role::User));
    for pair in rows.windows(2) {
        assert!(
            !(pair[0].role == Role::User && pair[1].role == Role::User),
            "two of the person's messages in a row"
        );
        assert!(
            pair[1].role != Role::Tool
                || !pair[0].tool_calls.is_empty()
                || pair[0].role == Role::Tool,
            "a tool result without the call before it"
        );
    }
    let last = rows.last().expect("rows");
    assert_eq!(last.role, Role::Assistant, "the turn ends with an answer");
    assert_eq!(last.status, ended.0);
    // The run record hangs on the answer row the turn started with: the first row after the
    // person's last message (tool rows and the rest of the answer follow it).
    let from = rows.iter().rposition(|m| m.role == Role::User).unwrap() + 1;
    let run = crate::runs::for_message(&db, rows[from].id)
        .unwrap()
        .expect("a run record for the answer");
    assert_eq!(run.stop, ended.1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plain_answer() {
    let st = app(scripted(vec![vec![
        text("Hello."),
        done(FinishReason::Stop),
    ]]));
    let conv = st.create_conversation().unwrap();
    turn(&st, conv.id, "hi").await;
    assert_sound(
        &st,
        conv.id,
        &["hi"],
        (MessageStatus::Complete, StopReason::Completed),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tool_call_then_an_answer_over_two_turns() {
    let call = StreamEvent::ToolCall {
        call: ToolCall {
            id: "c1".into(),
            name: "calc".into(),
            arguments: serde_json::json!({ "q": "6*7" }),
        },
    };
    // Per turn: a call, then the answer. The script repeats its last step, so the second turn's
    // call is the answer's step again: that turn answers at once.
    let st = app(scripted(vec![
        vec![call, done(FinishReason::ToolCalls)],
        vec![text("The answer is 42."), done(FinishReason::Stop)],
    ]));
    let conv = st.create_conversation().unwrap();
    turn(&st, conv.id, "what is 6*7?").await;
    assert_sound(
        &st,
        conv.id,
        &["what is 6*7?"],
        (MessageStatus::Complete, StopReason::Completed),
    );
    let rows = store::list_messages(&st.db().unwrap(), conv.id).unwrap();
    assert!(
        rows.iter().any(|m| m.role == Role::Tool),
        "the result is stored"
    );
    turn(&st, conv.id, "thanks").await;
    assert_sound(
        &st,
        conv.id,
        &["what is 6*7?", "thanks"],
        (MessageStatus::Complete, StopReason::Completed),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_cut_off_by_the_length_limit() {
    let st = app(scripted(vec![vec![
        text("The tide"),
        done(FinishReason::Length),
    ]]));
    let conv = st.create_conversation().unwrap();
    turn(&st, conv.id, "explain tides").await;
    assert_sound(
        &st,
        conv.id,
        &["explain tides"],
        (MessageStatus::Complete, StopReason::Length),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_fails_mid_answer() {
    let st = app(Arc::new(Scripted {
        steps: vec![vec![]],
        fail_after: Some("Hal"),
        calls: AtomicUsize::new(0),
    }));
    let conv = st.create_conversation().unwrap();
    turn(&st, conv.id, "hi").await;
    assert_sound(
        &st,
        conv.id,
        &["hi"],
        (MessageStatus::Error, StopReason::Failed),
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_the_person_stops() {
    let mut models = crate::models::ModelRegistry::default();
    models.register(
        "local:script".parse().unwrap(),
        Arc::new(crate::fake::FakeChatModel {
            delay: Duration::from_millis(20),
        }),
    );
    let mut s = AppState::in_memory().unwrap();
    s.models = models;
    let st = Arc::new(s);
    let mut settings = crate::settings::Settings::default();
    settings.slots.insert("chat".into(), "local:script".into());
    st.save_settings(&settings).unwrap();
    let conv = st.create_conversation().unwrap();
    let events = Arc::new(Mutex::new(Vec::new()));
    let e2 = Arc::clone(&events);
    send(&st, conv.id, "stop me".into(), move |e| {
        e2.lock().unwrap().push(e)
    })
    .unwrap();
    for _ in 0..2000 {
        if events
            .lock()
            .unwrap()
            .iter()
            .any(|e| matches!(e, ChatEvent::TextDelta { .. }))
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    assert!(stop(&st, conv.id));
    wait_over(&st, conv.id, &events).await;
    assert_sound(
        &st,
        conv.id,
        &["stop me"],
        (MessageStatus::Cancelled, StopReason::Cancelled),
    );
}

/// The #1936 bug: a note to the model stored as a message in the person's voice. The check
/// has to fail on it, or it guards nothing.
#[tokio::test(flavor = "multi_thread")]
#[should_panic(expected = "exactly what they typed")]
async fn a_note_stored_in_the_persons_voice_fails_the_check() {
    let st = app(scripted(vec![vec![
        text("Hello."),
        done(FinishReason::Stop),
    ]]));
    let conv = st.create_conversation().unwrap();
    turn(&st, conv.id, "hi").await;
    store::add_message(
        &st.db().unwrap(),
        conv.id,
        store::NewMessage::user_text("Nothing of that call ran; write it again."),
    )
    .unwrap();
    assert_sound(
        &st,
        conv.id,
        &["hi"],
        (MessageStatus::Complete, StopReason::Completed),
    );
}
