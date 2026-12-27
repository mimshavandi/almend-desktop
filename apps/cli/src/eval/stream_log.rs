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
        let mut f = self.file.lock().unwrap_or_else(|p| p.into_inner());
        if let Err(e) = writeln!(f, "{line}") {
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
}

impl futures_core::Stream for Tee {
    type Item = Result<StreamEvent, CoreError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let r = self.inner.as_mut().poll_next(cx);
        if let Poll::Ready(Some(Ok(ev))) = &r {
            match ev {
                StreamEvent::TextDelta { text } => self.text.push_str(text),
                StreamEvent::ReasoningDelta { text } => self.reasoning_chars += text.len(),
                StreamEvent::ToolCall { call } => self.calls.push(call.name.clone()),
                StreamEvent::Done {
                    finish_reason,
                    usage,
                } => {
                    self.log.write(&serde_json::json!({
                        "case": self.case, "round": self.round, "step": self.step,
                        "text": self.text, "tool_calls": self.calls,
                        "reasoning_chars": self.reasoning_chars,
                        "finish_reason": finish_reason, "usage": usage,
                    }));
                }
                _ => {}
            }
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
        assert!(log.error().is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}
