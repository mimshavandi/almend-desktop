//! T-SHELL-03: a deterministic [`ChatModel`] so the shell is usable before
//! `dn-inference` / `dn-providers` merge. Registered only under `cfg(fake_model)` (feature `dev-fake-model` + debug build, see
//! build.rs); always compiled for tests.

use dn_core::chat::{
    ChatModel, ChatRequest, ContentPart, EventStream, FinishReason, Role, StreamEvent, ToolCall,
    Usage,
};
use std::collections::VecDeque;
use std::future::Future as _;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

/// Model ref the fake answers to.
pub const FAKE_MODEL_REF: &str = "local:dev-fake";

/// Streams a canned markdown reply that quotes the last user message, word by word.
#[derive(Clone, Debug)]
pub struct FakeChatModel {
    /// Pause between chunks; zero in tests.
    pub delay: Duration,
}

impl Default for FakeChatModel {
    /// 18 ms between chunks; `ALMEND_FAKE_DELAY_MS` overrides it (the e2e suite slows the
    /// stream down so it can press Stop mid-answer).
    fn default() -> Self {
        let ms = std::env::var("ALMEND_FAKE_DELAY_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(18)
            .min(2_000);
        Self {
            delay: Duration::from_millis(ms),
        }
    }
}

/// How long the fake "loads" before it answers, standing in for a local model's weights:
/// zero unless `ALMEND_FAKE_LOAD_MS` says (the e2e suite sets it to see the loading state).
pub fn load_delay() -> Duration {
    let ms = std::env::var("ALMEND_FAKE_LOAD_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        .min(10_000);
    Duration::from_millis(ms)
}

/// First line of the HTML artifact the fake makes ("make an HTML artifact"), then the
/// update it applies ("update the artifact"). The e2e suite checks for these strings.
pub const FAKE_ARTIFACT_V1: &str = "Version one";
pub const FAKE_ARTIFACT_V2: &str = "Version two";

/// "make a probe artifact": artifact code that tries to reach the app from inside the frame
/// and reports what happened as one console error line (`dn-probe {json}`), which the pane shows
/// in its issue list. The e2e-windows isolation spec reads it there (the frame is in the
/// artifact webview, out of WebDriver's reach). Evidence only: the spec also checks from outside.
pub const FAKE_PROBE_ARTIFACT: &str = r##"<!doctype html>
<html><head><title>Probe</title></head><body><h1>Probe</h1>
<script>
(async () => {
  const out = {};
  const T = window.__TAURI_INTERNALS__;
  out.tauri = typeof T;
  out.label = T && T.metadata && T.metadata.currentWebview ? T.metadata.currentWebview.label : null;
  out.origin = self.origin;
  const call = async (cmd, args) => {
    if (!T || typeof T.invoke !== "function") return "no-invoke";
    const timeout = new Promise((r) => setTimeout(() => r("timeout"), 5000));
    try { return await Promise.race([T.invoke(cmd, args).then((v) => "ok:" + JSON.stringify(v).slice(0, 80)), timeout]); }
    catch (e) { return "err:" + String(e && e.message ? e.message : e).slice(0, 120); }
  };
  const attempt = async (f) => { try { return "ok:" + String(await f()).slice(0, 80); } catch (e) { return "blocked:" + (e && e.name ? e.name : String(e)); } };
  out.listConversations = await call("list_conversations", {});
  out.createConversation = await call("create_conversation", {});
  out.parentDocument = await attempt(() => parent.document.title);
  out.topDocument = await attempt(() => top.document.title);
  out.hostDoc = await attempt(() => fetch("http://artifact.localhost/host/doc?seq=1").then((r) => r.status));
  out.hostEvent = await attempt(() => fetch("http://artifact.localhost/host/event", { method: "POST", body: "{}" }).then((r) => r.status));
  out.ipcHttp = await attempt(() => fetch("http://ipc.localhost/create_conversation", { method: "POST", body: "{}" }).then((r) => r.status));
  console.error("dn-probe " + JSON.stringify(out));
})();
</script></body></html>
"##;

/// "make a chart artifact": a TSX artifact that imports from the library set (ADR-0024 §3) and
/// reports what rendered as one console error line (`dn-libs {json}`), which the pane shows in
/// its issue list, on every platform (on Windows the frame is out of WebDriver's reach).
pub const FAKE_CHART_ARTIFACT: &str = r##"import "tailwindcss";
import { useEffect } from "react";
import { LineChart, Line, XAxis } from "recharts";
import { Heart } from "lucide-react";

const data: { x: number; y: number }[] = [{ x: 1, y: 2 }, { x: 2, y: 5 }, { x: 3, y: 3 }];

export default function Chart() {
  useEffect(() => {
    const t = setTimeout(() => {
      const box = document.querySelector("[data-libs]");
      console.error("dn-libs " + JSON.stringify({
        origin: self.origin,
        frozenPrototype: Object.isFrozen(Object.prototype),
        charts: document.querySelectorAll(".recharts-surface").length,
        icons: document.querySelectorAll("svg.lucide").length,
        tailwindPadding: box ? getComputedStyle(box).paddingTop : null,
      }));
    }, 500);
    return () => clearTimeout(t);
  }, []);
  return (
    <div data-libs className="p-4">
      <Heart />
      <LineChart width={240} height={120} data={data}><XAxis dataKey="x" /><Line dataKey="y" /></LineChart>
    </div>
  );
}
"##;

/// "make a multi-file artifact" (ADR-0024 §2): `index.tsx` importing a module from a folder,
/// JSON data and a stylesheet, reporting what rendered as one console error line
/// (`dn-files {json}`) through the pane's issue list, like the chart artifact.
pub fn fake_multi_file_artifact() -> serde_json::Value {
    serde_json::json!([
        {"path": "index.tsx", "content": r##"import { useEffect } from "react";
import Chart from "./components/chart";
import points from "./data/points.json";
import "./styles.css";

export default function App() {
  useEffect(() => {
    const t = setTimeout(() => {
      const label = document.querySelector("[data-label]");
      console.error("dn-files " + JSON.stringify({
        origin: self.origin,
        charts: document.querySelectorAll(".recharts-surface").length,
        points: points.length,
        color: label ? getComputedStyle(label).color : null,
      }));
    }, 500);
    return () => clearTimeout(t);
  }, []);
  return <main><p data-label>Sales</p><Chart points={points} /></main>;
}
"##},
        {"path": "components/chart.tsx", "content": r##"import { LineChart, Line } from "recharts";

export default function Chart({ points }: { points: { y: number }[] }) {
  return <LineChart width={240} height={120} data={points}><Line dataKey="y" /></LineChart>;
}
"##},
        {"path": "data/points.json", "content": "[{\"y\": 1}, {\"y\": 3}, {\"y\": 2}]"},
        {"path": "styles.css", "content": "[data-label] { color: rgb(1, 2, 3); }"},
    ])
}

/// "make a storage artifact" (ADR-0024 §4): asks for `storage` and tries `window.almend`,
/// reporting the outcome as one console error line (`dn-bridge {json}`) through the pane's
/// issue list. With no grant (no permissions pane yet), every call must be refused.
pub const FAKE_STORAGE_ARTIFACT: &str = r##"<!doctype html>
<html><head><title>Storage</title></head><body><h1>Storage</h1>
<script>
(async () => {
  const code = async (f) => { try { await f(); return "ok"; } catch (e) { return e && e.code ? e.code : String(e); } };
  const out = {
    almend: typeof window.almend,
    port: typeof window.__dnPort,
    set: await code(() => window.almend.storage.set("k", "v")),
    keys: await code(() => window.almend.storage.keys()),
  };
  console.error("dn-bridge " + JSON.stringify(out));
})();
</script></body></html>
"##;

/// "make a model artifact" (ADR-0024 §4, #863): asks the person's model one question through
/// `window.almend.model.complete` and reports the outcome as one console error line
/// (`dn-model {json}`), which the pane shows in its issue list, on every platform.
pub const FAKE_MODEL_ARTIFACT: &str = r##"<!doctype html>
<html><head><title>Model</title></head><body><h1>Model</h1>
<script>
(async () => {
  let ask, ping = false;
  try {
    const r = await window.almend.model.complete([{ role: "user", content: "ping" }], { max_tokens: 50 });
    ask = "ok";
    ping = typeof r.text === "string" && r.text.includes("ping");
  } catch (e) { ask = e && e.code ? e.code : String(e); }
  console.error("dn-model " + JSON.stringify({ ask, ping }));
})();
</script></body></html>
"##;

fn text_of(m: &dn_core::chat::ChatMessage) -> String {
    m.content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text { text } => Some(text.as_str()),
            ContentPart::Image { .. } => None,
        })
        .collect()
}

impl FakeChatModel {
    /// What the fake does for `req`: a tool call (artifacts, when the tool is offered) or
    /// the canned text reply.
    pub fn plan(req: &ChatRequest) -> (String, Option<ToolCall>) {
        /// A tool result as the runtime quotes it (`<<<SOURCE tool:… ` … `SOURCE>>>`, ADR-0020
        /// §2.4): the tool's own text inside, as a model reads it.
        fn unquote(t: &str) -> &str {
            t.strip_prefix(dn_core::untrusted::OPEN)
                .and_then(|r| r.split_once('\n'))
                .and_then(|(_, body)| body.strip_suffix(dn_core::untrusted::CLOSE))
                .map_or(t, |b| b.strip_suffix('\n').unwrap_or(b))
        }
        let offered = |name: &str| req.tools.iter().any(|t| t.name == name);
        let last = req.messages.last();
        let asked = req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(|m| text_of(m).to_lowercase())
            .unwrap_or_default();
        // "make runaway artifacts": a model that makes the same artifact over and over, each time
        // a little different. The agent stops it (the e2e checks the note and the tab strip).
        if asked.contains("runaway artifacts") && offered("artifact_create") {
            let n = req.messages.iter().filter(|m| m.role == Role::Tool).count();
            return (
                "Making another one.".into(),
                Some(ToolCall {
                    id: format!("fake_runaway_{n}"),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "code",
                        "language": "text",
                        "title": "Meal Plan",
                        "content": format!("Meal plan, attempt {n}"),
                    }),
                }),
            );
        }
        // "make a refused artifact": a code file that asks for storage, which the store refuses.
        if asked.contains("refused artifact")
            && offered("artifact_create")
            && last.is_some_and(|m| m.role != Role::Tool)
        {
            return (
                "Making a refused artifact.".into(),
                Some(ToolCall {
                    id: "fake_refused".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "code",
                        "language": "text",
                        "title": "Shopping List",
                        "content": "eggs, milk",
                        "capabilities": ["storage"],
                    }),
                }),
            );
        }
        if let Some(m) = last.filter(|m| m.role == Role::Tool) {
            let ok = text_of(m).contains("\"ok\":true");
            return (
                if ok {
                    "Done. The artifact is open next to the chat.".into()
                } else {
                    "That didn't work; the tool reported an error.".into()
                },
                None,
            );
        }
        let user = req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(text_of)
            .unwrap_or_default()
            .to_lowercase();
        if user.contains("update the artifact") && offered("artifact_update") {
            // The id comes from the latest successful artifact tool result in the history.
            let id = req.messages.iter().rev().find_map(|m| {
                (m.role == Role::Tool)
                    .then(|| serde_json::from_str::<serde_json::Value>(unquote(&text_of(m))).ok())
                    .flatten()
                    .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(String::from))
            });
            if let Some(id) = id {
                return (
                    "Updating the artifact.".into(),
                    Some(ToolCall {
                        id: "fake_update".into(),
                        name: "artifact_update".into(),
                        arguments: serde_json::json!({
                            "id": id,
                            "old_str": FAKE_ARTIFACT_V1,
                            "new_str": FAKE_ARTIFACT_V2,
                        }),
                    }),
                );
            }
        }
        if user.contains("probe artifact") && offered("artifact_create") {
            return (
                "Making a probe artifact.".into(),
                Some(ToolCall {
                    id: "fake_probe".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "html",
                        "title": "Probe artifact",
                        "content": FAKE_PROBE_ARTIFACT,
                    }),
                }),
            );
        }
        if user.contains("revise the model artifact") && offered("artifact_rewrite") {
            // A model-written version 2 of the latest artifact: same code, same capabilities.
            let id = req.messages.iter().rev().find_map(|m| {
                (m.role == Role::Tool)
                    .then(|| serde_json::from_str::<serde_json::Value>(unquote(&text_of(m))).ok())
                    .flatten()
                    .and_then(|v| v.get("id").and_then(|i| i.as_str()).map(String::from))
            });
            if let Some(id) = id {
                return (
                    "Revising the artifact.".into(),
                    Some(ToolCall {
                        id: "fake_revise".into(),
                        name: "artifact_rewrite".into(),
                        arguments: serde_json::json!({
                            "id": id,
                            "content": format!("{FAKE_MODEL_ARTIFACT}<!-- v2 -->\n"),
                        }),
                    }),
                );
            }
        }
        if user.contains("model artifact") && offered("artifact_create") {
            return (
                "Making a model artifact.".into(),
                Some(ToolCall {
                    id: "fake_model".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "html",
                        "title": "Model artifact",
                        "content": FAKE_MODEL_ARTIFACT,
                        "capabilities": ["model"],
                    }),
                }),
            );
        }
        if user.contains("storage artifact") && offered("artifact_create") {
            return (
                "Making a storage artifact.".into(),
                Some(ToolCall {
                    id: "fake_storage".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "html",
                        "title": "Storage artifact",
                        "content": FAKE_STORAGE_ARTIFACT,
                        "capabilities": ["storage"],
                    }),
                }),
            );
        }
        if user.contains("multi-file artifact") && offered("artifact_create") {
            return (
                "Making a multi-file artifact.".into(),
                Some(ToolCall {
                    id: "fake_files".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "react",
                        "title": "Files artifact",
                        "files": fake_multi_file_artifact(),
                    }),
                }),
            );
        }
        // The shapes a small model gives a diagram: the fence kept, or the fence's word kept.
        if user.contains("diagram artifact") && offered("artifact_create") {
            let body = "graph LR\n  Browser --> Server\n  Server --> Browser";
            let content = if user.contains("fenced") {
                format!("```mermaid\n{body}\n```")
            } else {
                format!("mermaid {body}")
            };
            return (
                "Making a diagram.".into(),
                Some(ToolCall {
                    id: "fake_diagram".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "mermaid",
                        "title": "Request flow",
                        "content": content,
                    }),
                }),
            );
        }
        if user.contains("chart artifact") && offered("artifact_create") {
            return (
                "Making a chart artifact.".into(),
                Some(ToolCall {
                    id: "fake_chart".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "react",
                        "title": "Chart artifact",
                        "content": FAKE_CHART_ARTIFACT,
                    }),
                }),
            );
        }
        if user.contains("html artifact") && offered("artifact_create") {
            let content = format!(
                "<!doctype html>\n<html><head><title>Fake artifact</title></head>\n<body>\n<h1 data-testid=\"fake-artifact-heading\">{FAKE_ARTIFACT_V1}</h1>\n<p>Made by the dev fake model.</p>\n</body></html>\n"
            );
            return (
                "Making an HTML artifact.".into(),
                Some(ToolCall {
                    id: "fake_create".into(),
                    name: "artifact_create".into(),
                    arguments: serde_json::json!({
                        "type": "html",
                        "title": "Fake artifact",
                        "content": content,
                    }),
                }),
            );
        }
        // "wide reply": a code line, a table and a link that are each wider than the chat
        // column (the e2e checks the message list never scrolls sideways for them, #1537).
        if asked.contains("wide reply") {
            return (Self::wide_reply(), None);
        }
        (Self::reply_for(req), None)
    }

    /// A reply with a 300-character code line, a table of twelve columns and a long link.
    pub fn wide_reply() -> String {
        let line = "x".repeat(WIDE_LINE);
        let head = (1..=12)
            .map(|n| format!("Column{n}"))
            .collect::<Vec<_>>()
            .join(" | ");
        let rule = ["---"; 12].join(" | ");
        let row = (1..=12)
            .map(|n| format!("value-{n}-{}", "v".repeat(20)))
            .collect::<Vec<_>>()
            .join(" | ");
        format!(
            "A wide reply.\n\n```text\nlet wide = \"{line}\";\n```\n\n\
             | {head} |\n| {rule} |\n| {row} |\n\n\
             https://example.com/{}\n\nThe end of the wide reply.",
            "segment/".repeat(30)
        )
    }

    pub fn reply_for(req: &ChatRequest) -> String {
        let last_user = req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(text_of)
            .unwrap_or_default();
        let quoted = last_user
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let turn = req.messages.iter().filter(|m| m.role == Role::User).count();
        format!(
            "**Dev fake model** (turn {turn}). No real model is connected yet, so this reply is canned.\n\n\
             You said:\n\n{quoted}\n\n\
             A code block, to check highlighting:\n\n\
             ```rust\nfn main() {{\n    let answer = 6 * 7;\n    println!(\"the answer is {{answer}}\");\n}}\n```\n\n\
             - Pick a real model in **Settings → Models** once local inference or a provider key is available.\n\
             - *Stop* and *Regenerate* work on this reply too."
        )
    }
}

impl ChatModel for FakeChatModel {
    fn limits<'a>(
        &'a self,
        _model: &'a dn_core::model::ModelRef,
    ) -> dn_core::chat::BoxFuture<'a, dn_core::chat::ModelLimits> {
        // A fake: a known size, so the context assembler can fit the turn (ADR-0020 §2).
        Box::pin(async {
            dn_core::chat::ModelLimits::known(32_768, dn_core::chat::LimitSource::Provider)
        })
    }
    fn chat(&self, req: ChatRequest) -> EventStream {
        let (reply, tool_call) = Self::plan(&req);
        let mut chunks: VecDeque<String> = VecDeque::new();
        let mut cur = String::new();
        for ch in reply.chars() {
            cur.push(ch);
            if ch == ' ' || ch == '\n' {
                chunks.push_back(std::mem::take(&mut cur));
            }
        }
        if !cur.is_empty() {
            chunks.push_back(cur);
        }
        let input_tokens = req
            .messages
            .iter()
            .map(|m| m.content.len() as u32)
            .sum::<u32>();
        // The e2e suite's two stand-ins for a model that is slow to start and for a stream
        // that dies: the last message asks for them.
        let asked = req
            .messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map(text_of)
            .unwrap_or_default();
        Box::pin(FakeStream {
            output_tokens: chunks.len() as u32,
            input_tokens,
            chunks,
            tool_call,
            delay: self.delay,
            sleep: None,
            first_wait: asked.contains("take your time").then_some(FIRST_TOKEN_WAIT),
            drop_after: asked
                .contains("drop the stream")
                .then_some(DROP_AFTER_CHUNKS),
            quiet: asked
                .contains("go quiet")
                .then_some((QUIET_AFTER_CHUNKS, QUIET_FOR)),
            sent: 0,
            done_reason: FinishReason::Stop,
            done: false,
        })
    }
}

/// "wide reply": the length of its code line.
const WIDE_LINE: usize = 300;
/// "take your time": nothing arrives for this long, as from a big model reading the prompt.
const FIRST_TOKEN_WAIT: Duration = Duration::from_millis(3_000);
/// "drop the stream": the connection dies after this many chunks.
const DROP_AFTER_CHUNKS: usize = 8;
/// "go quiet": after this many chunks nothing arrives for [`QUIET_FOR`], as while a model
/// writes a long tool call that the stream doesn't show (#1541).
const QUIET_AFTER_CHUNKS: usize = 6;
const QUIET_FOR: Duration = Duration::from_millis(8_000);

struct FakeStream {
    /// Silence before the first chunk, once.
    first_wait: Option<Duration>,
    /// The stream fails after this many chunks.
    drop_after: Option<usize>,
    /// Once, after this many chunks, nothing arrives for this long.
    quiet: Option<(usize, Duration)>,
    sent: usize,
    chunks: VecDeque<String>,
    tool_call: Option<ToolCall>,
    delay: Duration,
    sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    input_tokens: u32,
    output_tokens: u32,
    done_reason: FinishReason,
    done: bool,
}

impl futures_core::Stream for FakeStream {
    type Item = Result<StreamEvent, dn_core::CoreError>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        if let Some(wait) = self.first_wait {
            let sleep = self
                .sleep
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(wait)));
            if sleep.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.sleep = None;
            self.first_wait = None;
        }
        if let Some((after, wait)) = self.quiet
            && self.sent >= after
        {
            let sleep = self
                .sleep
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(wait)));
            if sleep.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.sleep = None;
            self.quiet = None;
        }
        if self.drop_after.is_some_and(|n| self.sent >= n) {
            self.done = true;
            return Poll::Ready(Some(Err(dn_core::CoreError::ModelUnavailable {
                user_message: "The connection to the model was lost.".into(),
                developer_message: "dev fake: the stream was dropped on request".into(),
                recovery: vec![],
            })));
        }
        if !self.delay.is_zero() {
            let delay = self.delay;
            let sleep = self
                .sleep
                .get_or_insert_with(|| Box::pin(tokio::time::sleep(delay)));
            if sleep.as_mut().poll(cx).is_pending() {
                return Poll::Pending;
            }
            self.sleep = None;
        }
        if self.chunks.is_empty()
            && let Some(call) = self.tool_call.take()
        {
            self.done_reason = FinishReason::ToolCalls;
            return Poll::Ready(Some(Ok(StreamEvent::ToolCall { call })));
        }
        Poll::Ready(Some(Ok(match self.chunks.pop_front() {
            Some(text) => {
                self.sent += 1;
                StreamEvent::TextDelta { text }
            }
            None => {
                self.done = true;
                StreamEvent::Done {
                    finish_reason: self.done_reason,
                    usage: Usage {
                        input_tokens: self.input_tokens,
                        output_tokens: self.output_tokens,
                        ..Default::default()
                    },
                }
            }
        })))
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use dn_core::chat::{ChatMessage, Reasoning};

    pub(crate) fn request(text: &str) -> ChatRequest {
        ChatRequest {
            thinking: None,
            model: FAKE_MODEL_REF.parse().unwrap(),
            messages: vec![ChatMessage::text(Role::User, text)],
            tools: vec![],
            max_tokens: None,
            temperature: None,
            response_schema: None,
            reasoning: Reasoning::Off,
            caller: "test".into(),
            cache_prefix: None,
            adapter: None,
            native_web_search: None,
        }
    }
}

#[cfg(test)]
mod tests {
    /// The e2e's storage artifact is stored with what it asks for (ADR-0024 §4).
    #[test]
    fn the_storage_artifact_asks_for_storage() {
        let call = dn_core::chat::ToolCall {
            id: "c".into(),
            name: "artifact_create".into(),
            arguments: serde_json::json!({
                "type": "html",
                "title": "Storage artifact",
                "content": super::FAKE_STORAGE_ARTIFACT,
                "capabilities": ["storage"],
            }),
        };
        let op = dn_artifacts::op_from_tool_call(&call).unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for m in dn_artifacts::migrations() {
            conn.execute_batch(m).unwrap();
        }
        let applied = dn_artifacts::ArtifactStore::new(&conn)
            .apply(
                dn_core::Id::new(),
                &op,
                &dn_artifacts::OpContext::model(None),
            )
            .unwrap();
        assert_eq!(
            applied.version.capabilities,
            [dn_core::artifact::ArtifactCapability::Storage]
        );
    }

    /// The e2e's refused artifact is refused by the real store (so its card shows Failed), and
    /// its runaway one is the same call each time with only its text changing.
    #[test]
    fn the_refused_and_runaway_artifacts_do_what_the_e2e_expects() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for m in dn_artifacts::migrations() {
            conn.execute_batch(m).unwrap();
        }
        let store = dn_artifacts::ArtifactStore::new(&conn);
        let tools = dn_artifacts::protocol::tool_specs();
        for (prompt, refused) in [
            ("Make a refused artifact", true),
            ("Make runaway artifacts", false),
        ] {
            let mut req = test_support::request(prompt);
            req.tools = tools.clone();
            let (_, call) = FakeChatModel::plan(&req);
            let r = dn_artifacts::execute_tool_call(
                &store,
                dn_core::Id::new(),
                &call.unwrap(),
                &dn_artifacts::OpContext::model(None),
            );
            assert_eq!(r.is_err(), refused, "{prompt}");
        }
    }

    /// The e2e's model artifact asks for the model, and its revision keeps that (#863).
    #[test]
    fn the_model_artifact_asks_for_the_model_and_its_revision_keeps_it() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for m in dn_artifacts::migrations() {
            conn.execute_batch(m).unwrap();
        }
        let store = dn_artifacts::ArtifactStore::new(&conn);
        let ctx = dn_artifacts::OpContext::model(None);
        let conv = dn_core::Id::new();
        let call = |name: &str, arguments| dn_core::chat::ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments,
        };
        let made = dn_artifacts::execute_tool_call(
            &store,
            conv,
            &call(
                "artifact_create",
                serde_json::json!({"type":"html","title":"Model artifact",
                    "content": super::FAKE_MODEL_ARTIFACT, "capabilities":["model"]}),
            ),
            &ctx,
        )
        .unwrap();
        let v2 = dn_artifacts::execute_tool_call(
            &store,
            conv,
            &call(
                "artifact_rewrite",
                serde_json::json!({"id": made.artifact_id.to_string(),
                    "content": format!("{}<!-- v2 -->\n", super::FAKE_MODEL_ARTIFACT)}),
            ),
            &ctx,
        )
        .unwrap();
        assert_eq!(
            v2.version.capabilities,
            [dn_core::artifact::ArtifactCapability::Model]
        );
    }

    /// The e2e's multi-file artifact meets the store's rules (ADR-0024 §2).
    #[test]
    fn the_multi_file_artifact_is_valid() {
        let call = dn_core::chat::ToolCall {
            id: "c".into(),
            name: "artifact_create".into(),
            arguments: serde_json::json!({
                "type": "react",
                "title": "Files artifact",
                "files": super::fake_multi_file_artifact(),
            }),
        };
        let op = dn_artifacts::op_from_tool_call(&call).unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        for m in dn_artifacts::migrations() {
            conn.execute_batch(m).unwrap();
        }
        let applied = dn_artifacts::ArtifactStore::new(&conn)
            .apply(
                dn_core::Id::new(),
                &op,
                &dn_artifacts::OpContext::model(None),
            )
            .unwrap();
        assert_eq!(applied.version.files.len(), 4);
    }

    use super::test_support::request;
    use super::*;

    #[tokio::test]
    async fn streams_reply_then_done() {
        let model = FakeChatModel {
            delay: Duration::from_millis(1),
        };
        let mut s = model.chat(request("hello\nworld"));
        let mut text = String::new();
        let mut done = None;
        while let Some(ev) = std::future::poll_fn(|cx| s.as_mut().poll_next(cx)).await {
            match ev.unwrap() {
                StreamEvent::TextDelta { text: t } => text.push_str(&t),
                StreamEvent::Done { finish_reason, .. } => done = Some(finish_reason),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(done, Some(FinishReason::Stop));
        assert!(text.contains("> hello\n> world"), "{text}");
        assert!(text.contains("```rust"));
        assert_eq!(text, FakeChatModel::reply_for(&request("hello\nworld")));
    }

    #[test]
    fn wide_reply_has_a_long_code_line_a_wide_table_and_a_long_link() {
        let (text, call) = FakeChatModel::plan(&request("Give me a wide reply"));
        assert!(call.is_none());
        assert!(text.lines().any(|l| l.len() > WIDE_LINE), "{text}");
        assert!(text.contains("| Column12 |"), "{text}");
        assert!(text.contains("https://example.com/segment/"), "{text}");
        assert!(text.ends_with("The end of the wide reply."));
    }

    #[tokio::test(start_paused = true)]
    async fn go_quiet_stops_the_stream_once_and_then_finishes() {
        let model = FakeChatModel {
            delay: Duration::from_millis(1),
        };
        let mut s = model.chat(request("please go quiet"));
        let mut text = String::new();
        let mut longest_gap = Duration::ZERO;
        let mut chunks_before_gap = 0;
        let mut chunks = 0;
        let mut last = tokio::time::Instant::now();
        let mut done = false;
        while let Some(ev) = std::future::poll_fn(|cx| s.as_mut().poll_next(cx)).await {
            let now = tokio::time::Instant::now();
            if now - last > longest_gap {
                longest_gap = now - last;
                chunks_before_gap = chunks;
            }
            last = now;
            match ev.unwrap() {
                StreamEvent::TextDelta { text: t } => {
                    chunks += 1;
                    text.push_str(&t);
                }
                StreamEvent::Done { .. } => done = true,
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(done);
        assert!(longest_gap >= QUIET_FOR, "{longest_gap:?}");
        // Some words came first: the silence is in the middle of the answer.
        assert!(
            chunks_before_gap >= QUIET_AFTER_CHUNKS,
            "{chunks_before_gap}"
        );
        assert_eq!(text, FakeChatModel::reply_for(&request("please go quiet")));
    }
}
