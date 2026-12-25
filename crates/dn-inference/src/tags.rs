//! Incremental parser for the in-band tags local models emit:
//! `<think>…</think>` → reasoning, `<tool_call>{json}</tool_call>` → tool calls (Hermes /
//! Qwen convention, which [`crate::prompt`] also instructs and the grammar enforces).
//!
//! When the chat template already opened the think block (the rendered prompt ends with
//! `<think>`), start with [`TagParser::in_think`]. A `</think>` seen while in text (a
//! template that opened the block without telling us) is dropped rather than shown.

use dn_core::chat::{StreamEvent, ToolCall};

pub const THINK_OPEN: &str = "<think>";
pub const THINK_CLOSE: &str = "</think>";
pub const TOOL_OPEN: &str = "<tool_call>";
pub const TOOL_CLOSE: &str = "</tool_call>";
/// The app writes `<tool_response>` into the prompt after a tool ran. When a model echoes one
/// (its text is the tool's result, protocol and all: `<tool_response>` then `<<<SOURCE tool:`),
/// the block is dropped from the visible answer. A `<tool_response>` followed by anything else
/// is the model writing about the tag and is shown; so is an echo that never closes.
pub const RESPONSE_OPEN: &str = "<tool_response>";
pub const RESPONSE_CLOSE: &str = "</tool_response>";
/// What the host writes first inside a tool result (`dn_core::untrusted`); an echo has it.
const ECHO_MARK: &str = "<<<SOURCE tool:";
/// Every tag the parser understands.
pub const TAGS: [&str; 6] = [
    THINK_OPEN,
    THINK_CLOSE,
    TOOL_OPEN,
    TOOL_CLOSE,
    RESPONSE_OPEN,
    RESPONSE_CLOSE,
];

#[derive(Debug, PartialEq)]
enum State {
    Text,
    Think,
    Tool,
    /// Just after a `<tool_response>` in text: waiting to see whether the host's own block
    /// follows (`<<<SOURCE tool:`), which makes it an echo, or anything else, which makes it
    /// the model writing about the tag.
    Probe,
    /// Inside an echoed `<tool_response>`: read and held, dropped when it closes.
    Echo,
}

#[derive(Debug)]
pub struct TagParser {
    state: State,
    /// Unemitted text (may end in a partial tag).
    buf: String,
    tool_buf: String,
    /// An echoed block so far, shown as text if the answer ends before it closes.
    echo_buf: String,
    calls: u32,
    /// Whether the request offered tools. Off, a `<tool_call>` that holds a call is refused (see
    /// [`TagParser::refused`]); prose that merely mentions the tag is shown.
    tools: bool,
    /// Why a tool call was refused instead of shown or run: the answer holds a call that
    /// couldn't run, and the caller fails the turn with this message.
    refused: Option<&'static str>,
    /// Where the answer's text stands, to tell a tag written as an example from a call: inside
    /// a code fence, and the current line so far.
    in_fence: bool,
    line: String,
}

impl Default for TagParser {
    fn default() -> Self {
        Self::new()
    }
}

impl TagParser {
    /// Whether the text being read is inside `<think>`.
    pub fn reasoning(&self) -> bool {
        self.state == State::Think
    }

    /// Parser that starts in text and recognises `<think>` and `<tool_call>`.
    pub fn new() -> Self {
        Self {
            state: State::Text,
            buf: String::new(),
            tool_buf: String::new(),
            echo_buf: String::new(),
            calls: 0,
            tools: true,
            refused: None,
            in_fence: false,
            line: String::new(),
        }
    }

    /// Start inside a think block (the prompt already ends with `<think>`).
    pub fn in_think(mut self, yes: bool) -> Self {
        if yes {
            self.state = State::Think;
        }
        self
    }

    /// Whether tool calls may run. Off, a request without tools never yields `ToolCall` events,
    /// and a call the model wrote anyway is refused, not shown as the answer.
    pub fn with_tools(mut self, yes: bool) -> Self {
        self.tools = yes;
        self
    }

    fn tags(&self) -> &'static [&'static str] {
        match (&self.state, self.tools) {
            (State::Text, true) => &[THINK_OPEN, THINK_CLOSE, TOOL_OPEN, RESPONSE_OPEN],
            (State::Probe, _) => &[],
            (State::Text, false) => &[THINK_OPEN, THINK_CLOSE, TOOL_OPEN],
            (State::Think, _) => &[THINK_CLOSE],
            (State::Tool, _) => &[TOOL_CLOSE],
            (State::Echo, _) => &[RESPONSE_CLOSE],
        }
    }

    /// Set when the answer holds a tool call that did not run: the model wrote one with no tools
    /// offered, or one that can't be read. The text is then not shown; the caller fails the turn
    /// with this message, so a raw `<tool_call>` block is never the answer.
    pub fn refused(&self) -> Option<&'static str> {
        self.refused
    }

    /// Number of tool calls emitted so far.
    pub fn tool_calls(&self) -> u32 {
        self.calls
    }

    pub fn push(&mut self, chunk: &str) -> Vec<StreamEvent> {
        self.buf.push_str(chunk);
        let mut out = vec![];
        loop {
            if self.state == State::Probe {
                let t = self.buf.trim_start();
                if t.starts_with(ECHO_MARK) {
                    self.echo_buf.clear();
                    self.echo_buf.push_str(RESPONSE_OPEN);
                    self.state = State::Echo;
                } else if ECHO_MARK.starts_with(t) {
                    return out; // not enough text yet to tell
                } else {
                    self.state = State::Text;
                    self.emit(RESPONSE_OPEN, &mut out);
                }
                continue;
            }
            let tags = self.tags();
            // Earliest complete tag.
            let hit = tags
                .iter()
                .filter_map(|t| self.buf.find(t).map(|i| (i, *t)))
                .min_by_key(|(i, _)| *i);
            match hit {
                Some((i, tag)) => {
                    let before: String = self.buf[..i].to_string();
                    self.buf.drain(..i + tag.len());
                    self.emit(&before, &mut out);
                    self.transition(tag, &mut out);
                }
                None => {
                    // Keep back a suffix that could be the start of a tag.
                    let keep = tags
                        .iter()
                        .map(|t| partial_suffix(&self.buf, t))
                        .max()
                        .unwrap_or(0);
                    let cut = self.buf.len() - keep;
                    let ready: String = self.buf[..cut].to_string();
                    self.buf.drain(..cut);
                    self.emit(&ready, &mut out);
                    return out;
                }
            }
        }
    }

    /// Flush at end of generation. An unterminated tool call is parsed if its JSON is complete.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut out = vec![];
        let rest = std::mem::take(&mut self.buf);
        match self.state {
            // A mention of the tag, or an echo that never closed: the person sees it.
            State::Probe => {
                self.state = State::Text;
                self.emit(RESPONSE_OPEN, &mut out);
            }
            State::Echo => {
                self.state = State::Text;
                let held = std::mem::take(&mut self.echo_buf);
                self.emit(&held, &mut out);
            }
            _ => {}
        }
        self.emit(&rest, &mut out);
        if self.state == State::Tool {
            self.close_tool(false, &mut out);
        }
        self.state = State::Text;
        out
    }

    fn emit(&mut self, s: &str, out: &mut Vec<StreamEvent>) {
        if s.is_empty() {
            return;
        }
        match self.state {
            State::Text => {
                self.track(s);
                out.push(StreamEvent::TextDelta { text: s.into() });
            }
            State::Think => out.push(StreamEvent::ReasoningDelta { text: s.into() }),
            State::Tool => self.tool_buf.push_str(s),
            State::Probe => {}
            State::Echo => self.echo_buf.push_str(s),
        }
    }

    fn transition(&mut self, tag: &str, out: &mut Vec<StreamEvent>) {
        self.state = match tag {
            THINK_OPEN => State::Think,
            // With tools off, a tag in a code fence or code span, or not at the start of a
            // line, is the model writing about the tag: text.
            TOOL_OPEN if !self.tools && self.written_as_example() => {
                self.emit(TOOL_OPEN, out);
                State::Text
            }
            TOOL_OPEN => {
                self.tool_buf.clear();
                State::Tool
            }
            TOOL_CLOSE => {
                self.close_tool(true, out);
                State::Text
            }
            RESPONSE_OPEN => State::Probe,
            RESPONSE_CLOSE => {
                self.echo_buf.clear();
                State::Text
            }
            _ => State::Text,
        };
    }

    /// Keeps `in_fence` and `line` up to date with text shown.
    fn track(&mut self, s: &str) {
        for part in s.split_inclusive('\n') {
            self.line.push_str(part);
            if part.ends_with('\n') {
                if self.line.trim_start().starts_with("```") {
                    self.in_fence = !self.in_fence;
                }
                self.line.clear();
            }
        }
    }

    /// Whether a tag now is inside a code fence or an open code span, or follows text on its
    /// line.
    fn written_as_example(&self) -> bool {
        self.in_fence || self.line.matches('`').count() % 2 == 1 || !self.line.trim().is_empty()
    }

    /// `closed`: the closing tag was seen (not the end of the answer). With tools off, a mention
    /// of the tag in prose is held from its opening tag to here, then shown as written.
    fn close_tool(&mut self, closed: bool, out: &mut Vec<StreamEvent>) {
        let raw = std::mem::take(&mut self.tool_buf);
        let call =
            parse_tool_json(raw.trim()).or_else(|| parse_tool_json(&escape_controls(raw.trim())));
        match call {
            Some(_) if !self.tools => self.refused = Some(NO_TOOLS),
            Some((name, arguments)) => {
                self.calls += 1;
                out.push(StreamEvent::ToolCall {
                    call: ToolCall {
                        id: format!("call_{}", self.calls),
                        name,
                        arguments,
                    },
                });
            }
            // Written as a call but unreadable: never shown as the answer.
            None if looks_like_call(&raw) => {
                self.refused = Some(if closed { UNREADABLE } else { CUT_OFF });
            }
            // Prose that mentions the tag: shown.
            None => out.push(StreamEvent::TextDelta {
                text: format!("{TOOL_OPEN}{raw}{}", if closed { TOOL_CLOSE } else { "" }),
            }),
        }
    }
}

const NO_TOOLS: &str = "The model tried to call a tool, but no tools were offered for this \
                        answer, so nothing ran.";
const CUT_OFF: &str = "The answer ended in the middle of a tool call, so nothing ran.";
const UNREADABLE: &str = "The model wrote a tool call that could not be read, so nothing ran.";

/// Text that is an attempt at a call: JSON with a `name` key.
fn looks_like_call(raw: &str) -> bool {
    let t = raw.trim_start();
    t.starts_with('{') && t.contains("\"name\"")
}

/// `s` with raw control characters inside its JSON strings escaped. A model writing a long
/// `content` argument without a grammar puts real line breaks in the string, which JSON forbids.
fn escape_controls(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut in_str, mut esc) = (false, false);
    for c in s.chars() {
        if in_str && c.is_control() && !esc {
            match c {
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c => out.push_str(&format!("\\u{:04x}", c as u32)),
            }
            continue;
        }
        out.push(c);
        if esc {
            esc = false;
        } else if in_str && c == '\\' {
            esc = true;
        } else if c == '"' {
            in_str = !in_str;
        }
    }
    out
}

fn parse_tool_json(s: &str) -> Option<(String, serde_json::Value)> {
    let v: serde_json::Value = serde_json::from_str(s).ok()?;
    let name = v.get("name")?.as_str()?.to_string();
    let args = match v.get("arguments").or_else(|| v.get("parameters")) {
        Some(serde_json::Value::String(s)) => serde_json::from_str(s).ok()?,
        Some(a) => a.clone(),
        None => serde_json::json!({}),
    };
    Some((name, args))
}

/// Length of the longest suffix of `s` that is a proper prefix of `tag`.
fn partial_suffix(s: &str, tag: &str) -> usize {
    (1..tag.len().min(s.len() + 1))
        .rev()
        .find(|&n| s.is_char_boundary(s.len() - n) && tag.starts_with(&s[s.len() - n..]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(chunks: &[&str]) -> Vec<StreamEvent> {
        let mut p = TagParser::new();
        let mut out: Vec<StreamEvent> = chunks.iter().flat_map(|c| p.push(c)).collect();
        out.extend(p.finish());
        // Merge adjacent deltas so assertions don't depend on chunking.
        let mut merged: Vec<StreamEvent> = vec![];
        for e in out {
            match (merged.last_mut(), e) {
                (Some(StreamEvent::TextDelta { text: a }), StreamEvent::TextDelta { text: b }) => {
                    a.push_str(&b)
                }
                (
                    Some(StreamEvent::ReasoningDelta { text: a }),
                    StreamEvent::ReasoningDelta { text: b },
                ) => a.push_str(&b),
                (_, e) => merged.push(e),
            }
        }
        merged
    }

    #[test]
    fn plain_text_passes_through() {
        assert_eq!(
            run(&["Hel", "lo <b>"]),
            vec![StreamEvent::TextDelta {
                text: "Hello <b>".into()
            }]
        );
    }

    #[test]
    fn think_split_across_chunks() {
        assert_eq!(
            run(&["<th", "ink>plan</thi", "nk>answer"]),
            vec![
                StreamEvent::ReasoningDelta {
                    text: "plan".into()
                },
                StreamEvent::TextDelta {
                    text: "answer".into()
                }
            ]
        );
    }

    #[test]
    fn tool_call_parsed() {
        let ev = run(&[
            "Let me check.<tool",
            "_call>\n{\"name\": \"get_weather\", \"arguments\": {\"city\": \"Ber",
            "lin\"}}\n</tool_call>",
        ]);
        assert_eq!(
            ev,
            vec![
                StreamEvent::TextDelta {
                    text: "Let me check.".into()
                },
                StreamEvent::ToolCall {
                    call: ToolCall {
                        id: "call_1".into(),
                        name: "get_weather".into(),
                        arguments: json!({"city": "Berlin"})
                    }
                }
            ]
        );
    }

    #[test]
    fn unterminated_call_parsed_on_finish() {
        let ev = run(&["<tool_call>{\"name\":\"a\",\"arguments\":\"{}\"}"]);
        assert!(matches!(&ev[0], StreamEvent::ToolCall { call } if call.name == "a"));
    }

    #[test]
    fn starts_in_think_when_prompt_opened_it() {
        let mut p = TagParser::new().in_think(true);
        let mut ev = p.push("plan</think>answer");
        ev.extend(p.finish());
        assert_eq!(
            ev,
            vec![
                StreamEvent::ReasoningDelta {
                    text: "plan".into()
                },
                StreamEvent::TextDelta {
                    text: "answer".into()
                }
            ]
        );
    }

    #[test]
    fn lone_think_close_dropped() {
        assert_eq!(
            run(&["a</thi", "nk>b"]),
            vec![StreamEvent::TextDelta { text: "ab".into() }]
        );
    }

    #[test]
    fn a_call_without_tools_is_refused_not_shown() {
        let mut p = TagParser::new().with_tools(false);
        let mut ev = p.push("<tool_call>{\"name\":\"a\",\"arguments\":{}}</tool_call>");
        ev.extend(p.finish());
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(p.refused(), Some(NO_TOOLS));
        assert_eq!(p.tool_calls(), 0);
    }

    #[test]
    fn a_mention_of_the_tag_without_tools_is_still_text() {
        let mut p = TagParser::new().with_tools(false);
        let mut ev = p.push("Write <tool_call>like this</tool_call> in the prompt.");
        ev.extend(p.finish());
        let text: String = ev
            .iter()
            .map(|e| match e {
                StreamEvent::TextDelta { text } => text.as_str(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(
            text,
            "Write <tool_call>like this</tool_call> in the prompt."
        );
        assert_eq!(p.refused(), None);
    }

    /// The owner's report (Qwen3-30B-A3B, a chat skill that turned tools off): a space after the
    /// tag, `arguments` before `name`, real line breaks in `content`, and a closing tag.
    const SNAKE: &str = "<tool_call> {\"arguments\":{\"content\":\"import { useState } from 'react';\\n\n\
        export default function Snake() {\n  return <div>Snake</div>;\n}\",\"title\":\"Snake Game\",\
        \"type\":\"react\"},\"name\":\"artifact_create\"} </tool_call>";

    #[test]
    fn the_reported_snake_call_is_refused_without_tools() {
        let mut p = TagParser::new().with_tools(false);
        let mut ev = p.push(SNAKE);
        ev.extend(p.finish());
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(p.refused(), Some(NO_TOOLS));
    }

    #[test]
    fn the_reported_snake_call_runs_with_tools() {
        let ev = run(&[SNAKE]);
        let [StreamEvent::ToolCall { call }] = ev.as_slice() else {
            panic!("{ev:?}")
        };
        assert_eq!(call.name, "artifact_create");
        assert_eq!(call.arguments["title"], "Snake Game");
        assert!(
            call.arguments["content"]
                .as_str()
                .unwrap()
                .contains("export default")
        );
    }

    #[test]
    fn a_split_call_without_tools_is_refused_and_an_unclosed_mention_is_shown() {
        let mut p = TagParser::new().with_tools(false);
        let mut ev = p.push("<tool_");
        ev.extend(p.push("call> {\"arguments\":{},\"na"));
        ev.extend(p.push("me\":\"a\"} </tool_call>"));
        ev.extend(p.finish());
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(p.refused(), Some(NO_TOOLS));
        // An unclosed mention is held to the end of the answer, then shown as written.
        let mut p = TagParser::new().with_tools(false);
        let mut ev = p.push("Use <tool_call> to call a tool");
        ev.extend(p.finish());
        let text: String = ev
            .iter()
            .map(|e| match e {
                StreamEvent::TextDelta { text } => text.as_str(),
                other => panic!("unexpected {other:?}"),
            })
            .collect();
        assert_eq!(text, "Use <tool_call> to call a tool");
        assert_eq!(p.refused(), None);
    }

    #[test]
    fn a_tag_written_as_an_example_is_text_without_tools() {
        for text in [
            "Like this:\n```\n<tool_call>{\"name\":\"a\",\"arguments\":{}}</tool_call>\n```\nDone.",
            "Write `<tool_call>{\"name\":\"a\"}</tool_call>` to call.",
            "You write <tool_call>{\"name\":\"a\"}</tool_call> in the answer.",
        ] {
            let mut p = TagParser::new().with_tools(false);
            let mut ev = p.push(text);
            ev.extend(p.finish());
            assert_eq!(visible(&ev), text);
            assert_eq!(p.refused(), None, "{text}");
        }
        // A call at the start of a line, outside any fence, is still refused.
        let mut p = TagParser::new().with_tools(false);
        p.push("Sure.\n<tool_call>{\"name\":\"a\",\"arguments\":{}}</tool_call>");
        p.finish();
        assert_eq!(p.refused(), Some(NO_TOOLS));
        // After a closed fence the next line is a call again.
        let mut p = TagParser::new().with_tools(false);
        p.push("```\nx\n```\n<tool_call>{\"name\":\"a\"}</tool_call>");
        p.finish();
        assert_eq!(p.refused(), Some(NO_TOOLS));
    }

    #[test]
    fn a_call_cut_off_says_so_and_is_not_called_unreadable() {
        let mut p = TagParser::new();
        p.push("<tool_call>{\"name\":\"artifact_create\",\"arguments\":{\"content\":\"abc");
        p.finish();
        assert_eq!(p.refused(), Some(CUT_OFF));
    }

    #[test]
    fn a_call_that_cannot_be_read_is_refused_not_shown() {
        let mut p = TagParser::new();
        let mut ev = p.push("<tool_call>{\"name\":\"a\",\"arguments\":{\"x\":</tool_call>");
        ev.extend(p.finish());
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(p.refused(), Some(UNREADABLE));
    }

    fn visible(ev: &[StreamEvent]) -> String {
        ev.iter()
            .filter_map(|e| match e {
                StreamEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_echoed_tool_response_is_not_shown() {
        // The shape the model wrote after an artifact call: the host's own wrapper, tool id and
        // result, split anywhere across chunks.
        let echo = "Here it is.\n<tool_response>\n<<<SOURCE tool:artifact_create call=\"call_1\"\n{\"id\":\"a\",\"content\":\"graph TD\"}\nSOURCE>>>\n</tool_response>\nDone.";
        for step in [echo.len(), 7, 1] {
            let chunks: Vec<&str> = (0..echo.len())
                .step_by(step)
                .map(|i| &echo[i..(i + step).min(echo.len())])
                .collect();
            let ev = run(&chunks);
            assert_eq!(visible(&ev), "Here it is.\n\nDone.", "step {step}");
        }
    }

    #[test]
    fn a_mention_of_the_tag_is_kept_and_an_unfinished_echo_is_shown() {
        // Prose, a code fence, a lone closer, and a tool call after a plain mention.
        for text in [
            "The <tool_response> tag wraps a result. More text.",
            "```\n<tool_response>\nrain\n</tool_response>\n```\nDone.",
            "Close it with </tool_response> always.",
            "ends with the tag <tool_response>",
            "<tool_response>",
            "<tool_response>\n<<<SOURCE tool:a\nnever closed",
        ] {
            for step in [text.len(), 3, 1] {
                let chunks: Vec<&str> = (0..text.len())
                    .step_by(step)
                    .map(|i| &text[i..(i + step).min(text.len())])
                    .collect();
                assert_eq!(visible(&run(&chunks)), text, "{text:?} step {step}");
            }
        }
        let ev = run(&[
            "See <tool_response> here. <tool_call>{\"name\":\"a\",\"arguments\":\"{}\"}</tool_call>",
        ]);
        assert_eq!(visible(&ev), "See <tool_response> here. ");
        assert!(ev.iter().any(|e| matches!(e, StreamEvent::ToolCall { .. })));
    }

    #[test]
    fn a_tag_around_prose_is_kept_as_text() {
        let ev = run(&["<tool_call>oops</tool_call>"]);
        assert_eq!(
            ev,
            vec![StreamEvent::TextDelta {
                text: "<tool_call>oops</tool_call>".into()
            }]
        );
    }

    #[test]
    fn multibyte_safe() {
        assert_eq!(
            run(&["héllo <", "ü"]),
            vec![StreamEvent::TextDelta {
                text: "héllo <ü".into()
            }]
        );
    }

    #[test]
    fn the_think_block_is_counted_as_reasoning_and_nothing_after_it() {
        let mut p = TagParser::new();
        let mut seen = vec![];
        for piece in ["<think>", "hmm", "</think>", "The answer."] {
            let _ = p.push(piece);
            seen.push(p.reasoning());
        }
        assert_eq!(seen, [true, true, false, false]);
    }
}
