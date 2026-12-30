//! Incremental parser for the in-band tags local models emit:
//! `<think>…</think>` → reasoning, `<tool_call>{json}</tool_call>` → tool calls (Hermes /
//! Qwen convention, which [`crate::prompt`] also instructs and the grammar enforces).
//!
//! When the chat template already opened the think block (the rendered prompt ends with
//! `<think>`), start with [`TagParser::in_think`]. A `</think>` seen while in text (a
//! template that opened the block without telling us) is dropped rather than shown.

use dn_core::chat::{StreamEvent, ToolCall};
use std::time::{Duration, Instant};

/// While a call is written, a progress event goes out when it has grown by this many bytes since
/// the last one (the same steps as the harmony parser's)...
const PROGRESS_STEP_BYTES: usize = 256;
/// ...and no more often than this.
const PROGRESS_GAP: Duration = Duration::from_millis(250);
/// Longest function name sent in a progress event.
const PROGRESS_NAME_MAX: usize = 64;
/// How much of the call is looked at to find its name.
const PROGRESS_NAME_WINDOW: usize = 256;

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
    /// For a refused call: its size, and where its JSON stopped making sense, if it did.
    refused_at: (u32, Option<u32>, Option<String>),
    /// Where the answer's text stands, to tell a tag written as an example from a call: inside
    /// a code fence, and the current line so far.
    in_fence: bool,
    line: String,
    /// The call being written: its name, once it is known to be safe to send (`Some(None)`:
    /// not safe, so no progress is sent for it), and when and at what size the last progress
    /// event went out.
    progress_name: Option<Option<String>>,
    last_progress: Option<(Instant, usize)>,
    progress_gap: Duration,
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
            refused_at: (0, None, None),
            in_fence: false,
            line: String::new(),
            progress_name: None,
            last_progress: None,
            progress_gap: PROGRESS_GAP,
        }
    }

    #[cfg(test)]
    fn with_progress_gap(mut self, gap: Duration) -> Self {
        self.progress_gap = gap;
        self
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

    /// [`refused`](Self::refused) as the event that says so, when the model can be asked to
    /// write the call again; `None` for no refusal, and for one that no new try would change
    /// (no tools were offered for the answer).
    pub fn refusal(&self) -> Option<StreamEvent> {
        use dn_core::chat::ToolCallRefusal;
        let reason = match self.refused? {
            UNREADABLE => ToolCallRefusal::Unreadable,
            CUT_OFF => ToolCallRefusal::CutOff,
            _ => return None,
        };
        Some(StreamEvent::ToolCallRefused {
            reason,
            bytes: self.refused_at.0,
            stopped_at: self.refused_at.1,
            tool: self.refused_at.2.clone(),
        })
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
            State::Tool => {
                self.tool_buf.push_str(s);
                self.progress(out);
            }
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
                self.progress_name = None;
                self.last_progress = None;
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

    /// While a call is being written, says so: its name and how many bytes it has so far, never
    /// its text. A long call (a whole artifact as JSON) is held until it closes, and without this
    /// the chat looks hung. Sent each time the call has grown by [`PROGRESS_STEP_BYTES`] and the
    /// gap since the last one has passed, so a short call sends nothing. Only a call that starts
    /// `{"name": "…"` is reported, and only with a plain function name.
    fn progress(&mut self, out: &mut Vec<StreamEvent>) {
        if !self.tools {
            return;
        }
        if self.progress_name.is_none() {
            match leading_name(&self.tool_buf) {
                NameRead::Wait => return,
                NameRead::Name(n) => self.progress_name = Some(Some(n)),
                NameRead::No => self.progress_name = Some(None),
            }
        }
        let Some(Some(name)) = &self.progress_name else {
            return;
        };
        let bytes = self.tool_buf.len();
        if let Some((at, sent)) = self.last_progress {
            if bytes < sent + PROGRESS_STEP_BYTES || at.elapsed() < self.progress_gap {
                return;
            }
        } else if bytes < PROGRESS_STEP_BYTES {
            return;
        }
        self.last_progress = Some((Instant::now(), bytes));
        out.push(StreamEvent::ToolCallProgress {
            name: name.clone(),
            bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        });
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
                self.refused_at = refusal_place(raw.trim());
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

enum NameRead {
    /// Not enough of the call has arrived to say.
    Wait,
    Name(String),
    /// The call doesn't start with a plain name: nothing is sent for it.
    No,
}

/// The function name of a call that starts `{"name": "…"`, when it is 1 to
/// [`PROGRESS_NAME_MAX`] ASCII letters, digits and `_ . -`. A call that writes its arguments
/// first, or a name with anything else in it, gets none: what is sent is a label, never a piece
/// of the arguments.
fn leading_name(buf: &str) -> NameRead {
    // Whitespace-only, or a long run of it before the `{`: not a call that names itself.
    if buf.len() - buf.trim_start().len() > PROGRESS_NAME_WINDOW {
        return NameRead::No;
    }
    let mut rest = buf.trim_start();
    for want in ["{", "\"name\"", ":", "\""] {
        rest = rest.trim_start();
        if rest.is_empty() || want.starts_with(rest) && rest.len() < want.len() {
            return NameRead::Wait;
        }
        match rest.strip_prefix(want) {
            Some(r) => rest = r,
            None => return NameRead::No,
        }
    }
    let Some(end) = rest.find('"') else {
        return if rest.len() > PROGRESS_NAME_MAX || buf.len() > PROGRESS_NAME_WINDOW {
            NameRead::No
        } else {
            NameRead::Wait
        };
    };
    let name = &rest[..end];
    if name.is_empty()
        || name.len() > PROGRESS_NAME_MAX
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
    {
        return NameRead::No;
    }
    NameRead::Name(name.to_string())
}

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

/// The size of a call that couldn't be read, the function it named if it can be told, and the byte where its JSON stopped making sense
/// (counted from 1; the size itself when it simply ended early). Numbers only: the call isn't sent anywhere.
fn refusal_place(s: &str) -> (u32, Option<u32>, Option<String>) {
    let size = u32::try_from(s.len()).unwrap_or(u32::MAX);
    let at = serde_json::from_str::<serde_json::Value>(s).err().map(|e| {
        let before: usize = s
            .split('\n')
            .take(e.line().saturating_sub(1))
            .map(|l| l.len() + 1)
            .sum();
        u32::try_from((before + e.column()).min(s.len())).unwrap_or(u32::MAX)
    });
    let tool = match leading_name(s) {
        NameRead::Name(n) => Some(n),
        _ => None,
    };
    (size, at, tool)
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

    /// Progress events (name, bytes) from pushing `chunks` through a parser with no time gap.
    fn progress_of(chunks: &[String]) -> (Vec<(String, u32)>, Vec<StreamEvent>) {
        let mut p = TagParser::new().with_progress_gap(Duration::ZERO);
        let mut all = vec![];
        for c in chunks {
            all.extend(p.push(c));
        }
        all.extend(p.finish());
        let prog = all
            .iter()
            .filter_map(|e| match e {
                StreamEvent::ToolCallProgress { name, bytes } => Some((name.clone(), *bytes)),
                _ => None,
            })
            .collect();
        (prog, all)
    }

    fn call_chunks(name: &str, body_len: usize, step: usize) -> Vec<String> {
        let text = format!(
            "<tool_call>{{\"name\":\"{name}\",\"arguments\":{{\"source\":\"{}\"}}}}</tool_call>",
            "a".repeat(body_len)
        );
        text.as_bytes()
            .chunks(step)
            .map(|c| String::from_utf8(c.to_vec()).unwrap())
            .collect()
    }

    #[test]
    fn a_long_call_sends_progress_with_its_name_and_size_never_its_text() {
        let (prog, all) = progress_of(&call_chunks("artifact_create", 3000, 100));
        assert!(prog.len() >= 8, "{prog:?}");
        assert!(prog.iter().all(|(n, _)| n == "artifact_create"));
        assert!(prog.windows(2).all(|w| w[1].1 >= w[0].1 + 256), "{prog:?}");
        assert!(prog.last().unwrap().1 <= 3100);
        // The call itself still arrives whole, after the progress.
        assert!(matches!(all.last(), Some(StreamEvent::ToolCall { .. })));
        let progress_text: String = all
            .iter()
            .filter(|e| matches!(e, StreamEvent::ToolCallProgress { .. }))
            .map(|e| format!("{e:?}"))
            .collect();
        assert!(!progress_text.contains("aaaa"), "{progress_text}");
    }

    #[test]
    fn a_short_call_sends_no_progress() {
        let (prog, all) = progress_of(&call_chunks("web_search", 50, 7));
        assert!(prog.is_empty());
        assert!(matches!(all.last(), Some(StreamEvent::ToolCall { .. })));
    }

    #[test]
    fn progress_is_throttled_by_time_as_well_as_size() {
        let mut p = TagParser::new().with_progress_gap(Duration::from_secs(3600));
        let n: usize = call_chunks("artifact_create", 5000, 100)
            .iter()
            .flat_map(|c| p.push(c))
            .filter(|e| matches!(e, StreamEvent::ToolCallProgress { .. }))
            .count();
        assert_eq!(n, 1, "one at the first step, none until the gap passes");
    }

    #[test]
    fn a_call_split_inside_its_name_still_names_it() {
        let text = "<tool_call>{\"na".to_string();
        let mut chunks = vec![text, "me\": \"art".into(), "ifact_create\",".into()];
        chunks.push(format!(
            "\"arguments\":{{\"s\":\"{}\"}}}}</tool_call>",
            "b".repeat(600)
        ));
        let (prog, _) = progress_of(&chunks);
        assert!(!prog.is_empty());
        assert!(prog.iter().all(|(n, _)| n == "artifact_create"), "{prog:?}");
    }

    #[test]
    fn a_bad_overlong_or_late_name_gets_no_progress() {
        let long = "n".repeat(PROGRESS_NAME_MAX + 1);
        for name in [long.as_str(), "has space", "semi;colon", "a\\u0041", ""] {
            let (prog, _) = progress_of(&call_chunks(name, 2000, 50));
            assert!(prog.is_empty(), "{name:?}: {prog:?}");
        }
        // Arguments first: the name would have to come out of the arguments.
        let late = format!(
            "<tool_call>{{\"arguments\":{{\"name\":\"secret\",\"s\":\"{}\"}},\"name\":\"x\"}}</tool_call>",
            "c".repeat(2000)
        );
        let chunks: Vec<String> = late
            .as_bytes()
            .chunks(64)
            .map(|c| String::from_utf8(c.to_vec()).unwrap())
            .collect();
        let (prog, all) = progress_of(&chunks);
        assert!(prog.is_empty(), "{prog:?}");
        assert!(matches!(all.last(), Some(StreamEvent::ToolCall { .. })));
        // A name of exactly the longest length is fine.
        let ok = "n".repeat(PROGRESS_NAME_MAX);
        assert!(!progress_of(&call_chunks(&ok, 2000, 50)).0.is_empty());
    }

    #[test]
    fn no_progress_outside_a_tool_call() {
        let text = format!(
            "hello {} <think>{}</think>",
            "x".repeat(2000),
            "y".repeat(2000)
        );
        let chunks: Vec<String> = text
            .as_bytes()
            .chunks(64)
            .map(|c| String::from_utf8(c.to_vec()).unwrap())
            .collect();
        assert!(progress_of(&chunks).0.is_empty());
        // Tools off: a call is refused, so nothing says one is under way.
        let mut p = TagParser::new()
            .with_tools(false)
            .with_progress_gap(Duration::ZERO);
        let n = call_chunks("artifact_create", 3000, 100)
            .iter()
            .flat_map(|c| p.push(c))
            .filter(|e| matches!(e, StreamEvent::ToolCallProgress { .. }))
            .count();
        assert_eq!(n, 0);
    }

    #[test]
    fn spacing_unterminated_names_and_multibyte_text_are_handled() {
        let chunk = |t: &str, n: usize| -> Vec<String> {
            let cs: Vec<char> = t.chars().collect();
            cs.chunks(n).map(|c| c.iter().collect()).collect()
        };
        let body = "é".repeat(700);
        let spaced = format!(
            "<tool_call>\n {{ \"name\" :\n \"web_search\" , \"arguments\": {{\"q\": \"{body}\"}} }}</tool_call>"
        );
        let (prog, _) = progress_of(&chunk(&spaced, 37));
        assert!(
            !prog.is_empty() && prog.iter().all(|(n, _)| n == "web_search"),
            "{prog:?}"
        );
        // A name that never closes, or has an escaped quote, is never sent.
        let open = format!("<tool_call>{{\"name\":\"{}", "z".repeat(600));
        assert!(progress_of(&chunk(&open, 50)).0.is_empty());
        let esc = format!(
            "<tool_call>{{\"name\":\"a\\\"b\",\"arguments\":{{\"q\":\"{}\"}}}}</tool_call>",
            "q".repeat(900)
        );
        assert!(progress_of(&chunk(&esc, 50)).0.is_empty());
        // Endless whitespace before the call.
        let blank = format!("<tool_call>{}", " ".repeat(900));
        assert!(progress_of(&chunk(&blank, 50)).0.is_empty());
    }

    #[test]
    fn progress_restarts_for_the_next_call() {
        let mut chunks = call_chunks("first_tool", 800, 100);
        chunks.extend(call_chunks("second_tool", 800, 100));
        let (prog, _) = progress_of(&chunks);
        let first = prog.iter().position(|(n, _)| n == "second_tool").unwrap();
        assert!(prog[..first].iter().all(|(n, _)| n == "first_tool"));
        assert!(prog[first].1 < 600, "sizes restart: {prog:?}");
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
        // It says how big the call was and that its JSON simply ended there.
        let call = "{\"name\":\"artifact_create\",\"arguments\":{\"content\":\"abc";
        assert_eq!(
            p.refusal(),
            Some(StreamEvent::ToolCallRefused {
                reason: dn_core::chat::ToolCallRefusal::CutOff,
                bytes: call.len() as u32,
                stopped_at: Some(call.len() as u32),
                tool: Some("artifact_create".into()),
            }),
            "a call that was cut off can be written again"
        );
    }

    #[test]
    fn a_call_that_cannot_be_read_is_refused_not_shown() {
        let mut p = TagParser::new();
        let mut ev = p.push("<tool_call>{\"name\":\"a\",\"arguments\":{\"x\":</tool_call>");
        ev.extend(p.finish());
        assert!(ev.is_empty(), "{ev:?}");
        assert_eq!(p.refused(), Some(UNREADABLE));
        // `{"name":"a","arguments":{"x":` then nothing: it ends where the value should start.
        let call = "{\"name\":\"a\",\"arguments\":{\"x\":";
        assert_eq!(
            p.refusal(),
            Some(StreamEvent::ToolCallRefused {
                reason: dn_core::chat::ToolCallRefusal::Unreadable,
                bytes: call.len() as u32,
                stopped_at: Some(call.len() as u32),
                tool: Some("a".into()),
            })
        );
    }

    #[test]
    fn text_before_a_call_keeps_its_last_word_however_the_chunks_fall() {
        let call = "<tool_call>{\"name\":\"artifact_create\",\"arguments\":{}}</tool_call>";
        let text = "For now, I'll generate a simple SVG artifact.";
        let whole = format!("{text}\n{call}");
        // Every way of cutting the stream in two, and in single characters.
        for cut in 0..=whole.len() {
            if !whole.is_char_boundary(cut) {
                continue;
            }
            let ev = {
                let mut p = TagParser::new().with_tools(true);
                let mut out = p.push(&whole[..cut]);
                out.extend(p.push(&whole[cut..]));
                out.extend(p.finish());
                out
            };
            assert_eq!(visible(&ev).trim_end(), text, "cut at {cut}");
        }
        let mut p = TagParser::new().with_tools(true);
        let mut out: Vec<StreamEvent> =
            whole.chars().flat_map(|c| p.push(&c.to_string())).collect();
        out.extend(p.finish());
        assert_eq!(visible(&out).trim_end(), text);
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
