//! An opt-in log of every model call of an eval run (`--stream-log <file>`): what the model
//! wrote before a tool call, which calls it made, why the call ended and the token counts. It
//! is for checking stops, cut-offs and tool-call shapes from a file instead of a scratch build.
//! Reasoning text is not kept, only its size.

use std::io::Write;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use dn_core::CoreError;
use dn_core::chat::{ChatModel, ChatRequest, EventStream, StreamEvent};

/// The file the lines go to, and the first write error (reported when the run ends).
pub struct StreamLog {
    file: Mutex<std::fs::File>,
    error: Mutex<Option<String>>,
}

impl StreamLog {
    /// Opens the file for appending; a second run on the same file adds lines.
    pub fn open(path: &Path) -> Result<Arc<Self>, String> {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| format!("--stream-log {}: {e}", path.display()))?;
        Ok(Arc::new(Self {
            file: Mutex::new(file),
            error: Mutex::new(None),
        }))
    }

    /// The first write error, if any line could not be written.
    pub fn error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn write(&self, line: &serde_json::Value) {
        // One write per line, so two processes appending to one file don't interleave.
        let bytes = format!("{line}\n");
        let mut f = self.file.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = f.write_all(bytes.as_bytes()) {
            self.error
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_or_insert(format!("--stream-log: {e}"));
        }
    }
}

/// A chat model that logs the calls of one case and round, then passes the events through.
pub struct Logged<'a> {
    pub inner: &'a dyn ChatModel,
    pub log: Arc<StreamLog>,
    pub case: String,
    pub round: u32,
    pub step: std::sync::atomic::AtomicU32,
}

impl ChatModel for Logged<'_> {
    fn chat(&self, req: ChatRequest) -> EventStream {
        let step = self.step.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Box::pin(Tee {
            inner: self.inner.chat(req),
            log: self.log.clone(),
            case: self.case.clone(),
            round: self.round,
            step,
            text: String::new(),
            calls: Vec::new(),
            reasoning_chars: 0,
            refused: None,
            written: false,
        })
    }
    fn limits<'b>(
        &'b self,
        m: &'b dn_core::model::ModelRef,
    ) -> dn_core::chat::BoxFuture<'b, dn_core::chat::ModelLimits> {
        self.inner.limits(m)
    }
    fn count_tokens(&self, req: &ChatRequest) -> Option<Result<u32, CoreError>> {
        self.inner.count_tokens(req)
    }
}

struct Tee {
    inner: EventStream,
    log: Arc<StreamLog>,
    case: String,
    round: u32,
    step: u32,
    text: String,
    calls: Vec<String>,
    reasoning_chars: usize,
    /// The model wrote a tool call that couldn't run (`unreadable` or `cut_off`), so it is asked
    /// to write it again, or the turn fails.
    refused: Option<dn_core::chat::ToolCallRefusal>,
    /// A line for this call is already in the file.
    written: bool,
}

impl Tee {
    /// Writes the call's line once. `finish_reason` and `usage` are null when the stream never
    /// said them; `ended` says how the stream ended: `done`, `error: …`, `ended without Done`
    /// or `dropped` (the caller stopped reading, as a cancel does).
    fn write_line(
        &mut self,
        finish_reason: Option<dn_core::chat::FinishReason>,
        usage: Option<&dn_core::chat::Usage>,
        ended: &str,
    ) {
        if std::mem::replace(&mut self.written, true) {
            return;
        }
        self.log.write(&serde_json::json!({
            "case": self.case, "round": self.round, "step": self.step,
            "text": self.text, "tool_calls": self.calls,
            "reasoning_chars": self.reasoning_chars,
            "refused": self.refused,
            "finish_reason": finish_reason, "usage": usage, "ended": ended,
        }));
    }
}

impl Drop for Tee {
    fn drop(&mut self) {
        self.write_line(None, None, "dropped");
    }
}

impl futures_core::Stream for Tee {
    type Item = Result<StreamEvent, CoreError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let r = self.inner.as_mut().poll_next(cx);
        match &r {
            Poll::Ready(Some(Ok(ev))) => match ev {
                StreamEvent::TextDelta { text } => self.text.push_str(text),
                StreamEvent::ReasoningDelta { text } => {
                    self.reasoning_chars += text.chars().count()
                }
                StreamEvent::ToolCall { call } => self.calls.push(call.name.clone()),
                StreamEvent::ToolCallRefused { reason, .. } => self.refused = Some(*reason),
                StreamEvent::Done {
                    finish_reason,
                    usage,
                } => self.write_line(Some(*finish_reason), Some(usage), "done"),
                _ => {}
            },
            Poll::Ready(Some(Err(e))) => self.write_line(None, None, &format!("error: {e}")),
            Poll::Ready(None) => self.write_line(None, None, "ended without Done"),
            Poll::Pending => {}
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::chat::{FinishReason, ToolCall, Usage};
    use futures_core::Stream;

    struct Fixed(Vec<StreamEvent>);

    impl ChatModel for Fixed {
        fn chat(&self, _req: ChatRequest) -> EventStream {
            struct S(std::vec::IntoIter<StreamEvent>);
            impl Stream for S {
                type Item = Result<StreamEvent, CoreError>;
                fn poll_next(
                    mut self: Pin<&mut Self>,
                    _: &mut Context<'_>,
                ) -> Poll<Option<Self::Item>> {
                    Poll::Ready(self.0.next().map(Ok))
                }
            }
            Box::pin(S(self.0.clone().into_iter()))
        }
        fn limits<'b>(
            &'b self,
            _: &'b dn_core::model::ModelRef,
        ) -> dn_core::chat::BoxFuture<'b, dn_core::chat::ModelLimits> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn a_call_is_logged_with_its_text_calls_finish_reason_and_tokens() {
        let dir = std::env::temp_dir().join(format!("dn-stream-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log.jsonl");
        let log = StreamLog::open(&path).unwrap();
        let model = Fixed(vec![
            StreamEvent::TextDelta {
                text: "I'll make ".into(),
            },
            StreamEvent::TextDelta { text: "it.".into() },
            StreamEvent::ReasoningDelta { text: "hmm".into() },
            StreamEvent::ToolCall {
                call: ToolCall {
                    id: "1".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({}),
                },
            },
            StreamEvent::Done {
                finish_reason: FinishReason::ToolCalls,
                usage: Usage {
                    input_tokens: 10,
                    output_tokens: 7,
                    ..Usage::default()
                },
            },
        ]);
        let logged = Logged {
            inner: &model,
            log: log.clone(),
            case: "c".into(),
            round: 2,
            step: std::sync::atomic::AtomicU32::new(0),
        };
        let req: ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:y", "messages": [], "caller": "test"
        }))
        .unwrap();
        let mut s = logged.chat(req);
        while std::future::poll_fn(|cx| s.as_mut().poll_next(cx))
            .await
            .is_some()
        {}
        let line: serde_json::Value = serde_json::from_str(
            std::fs::read_to_string(&path)
                .unwrap()
                .lines()
                .next()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(line["case"], "c");
        assert_eq!(line["round"], 2);
        assert_eq!(line["text"], "I'll make it.");
        assert_eq!(line["tool_calls"][0], "artifact_create");
        assert_eq!(line["reasoning_chars"], 3);
        assert_eq!(line["finish_reason"], "tool_calls");
        assert_eq!(line["usage"]["output_tokens"], 7);
        assert_eq!(line["ended"], "done");
        assert!(line["refused"].is_null());
        assert!(log.error().is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    async fn lines_of(
        events: Vec<Result<StreamEvent, CoreError>>,
        drop_after: Option<usize>,
    ) -> Vec<serde_json::Value> {
        struct Scripted(Vec<Result<StreamEvent, CoreError>>);
        impl ChatModel for Scripted {
            fn chat(&self, _req: ChatRequest) -> EventStream {
                struct S(std::vec::IntoIter<Result<StreamEvent, CoreError>>);
                impl Stream for S {
                    type Item = Result<StreamEvent, CoreError>;
                    fn poll_next(
                        mut self: Pin<&mut Self>,
                        _: &mut Context<'_>,
                    ) -> Poll<Option<Self::Item>> {
                        Poll::Ready(self.0.next())
                    }
                }
                let v: Vec<_> = self
                    .0
                    .iter()
                    .map(|r| match r {
                        Ok(e) => Ok(e.clone()),
                        Err(_) => Err(CoreError::Cancelled),
                    })
                    .collect();
                Box::pin(S(v.into_iter()))
            }
            fn limits<'b>(
                &'b self,
                _: &'b dn_core::model::ModelRef,
            ) -> dn_core::chat::BoxFuture<'b, dn_core::chat::ModelLimits> {
                unreachable!()
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "dn-stream-log-{}-{}",
            std::process::id(),
            events.len()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("log.jsonl");
        let log = StreamLog::open(&path).unwrap();
        let model = Scripted(events);
        let logged = Logged {
            inner: &model,
            log,
            case: "c".into(),
            round: 0,
            step: std::sync::atomic::AtomicU32::new(0),
        };
        let req: ChatRequest = serde_json::from_value(serde_json::json!({
            "model": "local:y", "messages": [], "caller": "test"
        }))
        .unwrap();
        let mut s = logged.chat(req);
        let mut n = 0;
        while drop_after.is_none_or(|k| n < k)
            && std::future::poll_fn(|cx| s.as_mut().poll_next(cx))
                .await
                .is_some()
        {
            n += 1;
        }
        drop(s);
        let out = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        std::fs::remove_dir_all(dir).ok();
        out
    }

    fn text(t: &str) -> Result<StreamEvent, CoreError> {
        Ok(StreamEvent::TextDelta { text: t.into() })
    }

    #[tokio::test]
    async fn a_stream_that_errors_ends_without_done_or_is_dropped_still_writes_a_line() {
        let errored = lines_of(
            vec![
                text("For now, I'll make an artifac"),
                Err(CoreError::Cancelled),
            ],
            None,
        )
        .await;
        assert_eq!(errored.len(), 1);
        assert_eq!(errored[0]["text"], "For now, I'll make an artifac");
        assert!(errored[0]["finish_reason"].is_null());
        assert!(errored[0]["ended"].as_str().unwrap().starts_with("error"));

        let no_done = lines_of(vec![text("abc")], None).await;
        assert_eq!(no_done.len(), 1);
        assert_eq!(no_done[0]["ended"], "ended without Done");

        let dropped = lines_of(vec![text("abc"), text("def")], Some(1)).await;
        assert_eq!(dropped.len(), 1);
        assert_eq!(dropped[0]["text"], "abc");
        assert_eq!(dropped[0]["ended"], "dropped");
    }

    #[tokio::test]
    async fn a_refused_call_is_marked_on_its_line() {
        let l = lines_of(
            vec![
                text("I'll write it."),
                Ok(StreamEvent::ToolCallRefused {
                    reason: dn_core::chat::ToolCallRefusal::Unreadable,
                    bytes: 9,
                    stopped_at: None,
                    tool: None,
                }),
                Ok(StreamEvent::Done {
                    finish_reason: dn_core::chat::FinishReason::Stop,
                    usage: dn_core::chat::Usage::default(),
                }),
            ],
            None,
        )
        .await;
        assert_eq!(l[0]["refused"], "unreadable");
        assert_eq!(l[0]["tool_calls"], serde_json::json!([]));
    }
}
