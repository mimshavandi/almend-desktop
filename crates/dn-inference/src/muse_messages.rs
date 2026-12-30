//! Muse Glimmer writes a turn as messages, each addressed to a recipient:
//! `<|start|>assistant to=RECIPIENT<|message|>text<|eom|>` (more follows) or `<|eot|>` (the turn
//! ends). `to=self` is its reasoning, `to=commentary` and `to=user` are text for the person, and
//! any other recipient is a tool call, written in the template's `<atem:function_calls>` form:
//! `<atem:invoke name="NAME">` holding `<atem:parameter name="KEY">VALUE</atem:parameter>`.
//!
//! This turns that into the `<think>…</think>` and `<tool_call>{"name":…,"arguments":…}</tool_call>`
//! form [`crate::tags::TagParser`] already reads, as [`crate::mistral_calls`] does for Mistral 4,
//! so the rest of the app sees ordinary reasoning, text and calls. A call's string parameters
//! stream through as they are written, so a long artifact reports progress; other types wait for
//! their closing tag and are written as JSON (a value that isn't valid JSON makes the call
//! unreadable and it runs nothing, as for any call).
//!
//! The four markers are control tokens, recognised by id only: text the model writes that
//! spells `<|start|>` starts nothing. A message that is not the assistant's, or more than
//! [`MAX_MESSAGES`] messages in one turn, stops generation.

use dn_core::chat::ToolSpec;
use serde_json::Value;
use std::collections::HashMap;

pub const START: &str = "<|start|>";
pub const MESSAGE: &str = "<|message|>";
pub const EOM: &str = "<|eom|>";
pub const EOT: &str = "<|eot|>";
/// The spellings of the four markers, in the order of [`Mark`].
pub const MARKERS: [&str; 4] = [START, MESSAGE, EOM, EOT];

/// Most messages in one turn: reasoning, a few notes before a call, and the call.
pub const MAX_MESSAGES: u32 = 12;

const INVOKE: &str = "<atem:invoke name=\"";
const INVOKE_END: &str = "</atem:invoke>";
const PARAM: &str = "<atem:parameter name=\"";
const PARAM_END: &str = "</atem:parameter>";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Start,
    Message,
    Eom,
    Eot,
}

/// What a message's recipient makes it.
#[derive(Debug, PartialEq)]
enum Kind {
    Reasoning,
    Text,
    Call,
}

#[derive(Debug, PartialEq)]
enum Where {
    /// After `<|start|>` (and at the start of the turn, where the prompt ended with it): the
    /// role and recipient, up to `<|message|>`.
    Header,
    Body(Kind),
    /// After a message ended and before the next `<|start|>`: nothing is written.
    Between,
}

/// Where a call's text is.
#[derive(Debug, PartialEq)]
enum Atem {
    /// Looking for `<atem:invoke name="`.
    Pre,
    /// Reading the function name.
    Name,
    /// Between parameters.
    Params,
    /// Reading a parameter's key.
    Key,
    /// Reading a parameter's value; `true` when it is a string, which streams.
    Value(bool),
    /// After `</atem:invoke>`.
    Done,
    /// The message is a JSON call, `{"name":…,"arguments":…}`, the form this app's tool prompt
    /// asks for: the model writes it after an address of its own, such as `to=tool_call>`.
    Json,
}

#[derive(Debug)]
pub struct MuseMessages {
    at: Where,
    header: String,
    atem: Atem,
    /// Call text not yet read (a tag may be split across tokens).
    buf: String,
    /// The call's parameters' types, by function, then key: `true` for a string.
    strings: HashMap<String, HashMap<String, bool>>,
    function: String,
    key: String,
    raw: String,
    first_param: bool,
    messages: u32,
    stopped: bool,
}

impl MuseMessages {
    pub fn new(tools: &[ToolSpec]) -> Self {
        Self {
            // The prompt ends with `<|start|>assistant`: the model writes the recipient.
            at: Where::Header,
            header: String::new(),
            atem: Atem::Pre,
            buf: String::new(),
            strings: tools
                .iter()
                .map(|t| (t.name.clone(), string_params(&t.input_schema)))
                .collect(),
            function: String::new(),
            key: String::new(),
            raw: String::new(),
            first_param: true,
            messages: 0,
            stopped: false,
        }
    }

    /// The model began a message that isn't the assistant's, or wrote [`MAX_MESSAGES`]. The
    /// caller stops generating; nothing more is read.
    pub fn stopped(&self) -> bool {
        self.stopped
    }

    /// The rewrite for one sampled token: a marker (by id) or, for any other token, its decoded
    /// text, if any. This is the worker's dispatch, so tests can drive it with plain ids.
    pub fn token<T: PartialEq>(
        &mut self,
        ids: [&T; 4],
        token: &T,
        text: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let marks = [Mark::Start, Mark::Message, Mark::Eom, Mark::Eot];
        match ids.iter().position(|id| *id == token) {
            Some(i) => Some(self.mark(marks[i])),
            None => text().map(|t| self.text(&t)),
        }
    }

    pub fn mark(&mut self, mark: Mark) -> String {
        if self.stopped {
            return String::new();
        }
        match mark {
            Mark::Start => {
                let out = self.end_message();
                self.header.clear();
                self.at = Where::Header;
                out
            }
            Mark::Message => {
                if self.at != Where::Header {
                    return String::new();
                }
                self.messages += 1;
                if self.messages > MAX_MESSAGES {
                    self.stopped = true;
                    return String::new();
                }
                let Some(kind) = self.kind() else {
                    self.stopped = true;
                    return String::new();
                };
                let open = match kind {
                    Kind::Reasoning => "<think>",
                    Kind::Text | Kind::Call => "",
                };
                if kind == Kind::Call {
                    self.atem = Atem::Pre;
                    self.buf.clear();
                }
                self.at = Where::Body(kind);
                open.into()
            }
            Mark::Eom | Mark::Eot => self.end_message(),
        }
    }

    /// Text the model wrote.
    pub fn text(&mut self, s: &str) -> String {
        if self.stopped {
            return String::new();
        }
        match &self.at {
            Where::Header => {
                self.header.push_str(s);
                // A role that is on its way to being anything but the assistant's.
                let h = self.header.trim_start();
                let word = h.split_whitespace().next().unwrap_or("");
                if !word.is_empty()
                    && !"to=".starts_with(word)
                    && !word.starts_with("to=")
                    && !"assistant".starts_with(word)
                    && !word.starts_with("assistant")
                {
                    self.stopped = true;
                }
                // Muse writes a JSON call after its address without `<|message|>` between
                // them (seen: `to=tool_call>\n{"name":…}`), so a `{` after an address starts
                // the message.
                match self.header.find('{') {
                    Some(i) if !self.stopped && self.header[..i].contains("to=") => {
                        let body = self.header.split_off(i);
                        let mut out = self.mark(Mark::Message);
                        out.push_str(&self.text(&body));
                        out
                    }
                    _ => String::new(),
                }
            }
            Where::Body(Kind::Reasoning) | Where::Body(Kind::Text) => s.into(),
            Where::Body(Kind::Call) => {
                self.buf.push_str(s);
                self.call_text()
            }
            Where::Between => String::new(),
        }
    }

    /// What closes a message still open, at the end of the turn.
    pub fn finish(&mut self) -> String {
        self.end_message()
    }

    /// The recipient and role the header names: `assistant to=self`, ` to=user`, and so on.
    fn kind(&self) -> Option<Kind> {
        let mut words = self.header.split_whitespace().peekable();
        if let Some(first) = words.peek()
            && !first.starts_with("to=")
        {
            if *first != "assistant" {
                return None;
            }
            words.next();
        }
        let recipient = words.find_map(|w| w.strip_prefix("to="));
        Some(match recipient {
            Some("self") => Kind::Reasoning,
            None | Some("") | Some("commentary") | Some("user") => Kind::Text,
            Some(_) => Kind::Call,
        })
    }

    fn end_message(&mut self) -> String {
        let out = match std::mem::replace(&mut self.at, Where::Between) {
            Where::Body(Kind::Reasoning) => "</think>".into(),
            Where::Body(Kind::Call) => self.end_call(),
            _ => String::new(),
        };
        self.buf.clear();
        out
    }

    /// Reads what's in `buf` as far as it can, giving the JSON text for it.
    fn call_text(&mut self) -> String {
        let mut out = String::new();
        loop {
            match self.atem {
                Atem::Pre => match self.buf.find(INVOKE) {
                    Some(i) => {
                        self.buf.drain(..i + INVOKE.len());
                        self.atem = Atem::Name;
                    }
                    None if self.buf.trim_start().starts_with('{') => {
                        self.atem = Atem::Json;
                        out.push_str("<tool_call>");
                        out.push_str(&std::mem::take(&mut self.buf));
                        return out;
                    }
                    // Not yet known what it is: kept, up to a limit, then shown as text.
                    None => return out,
                },
                Atem::Json => {
                    out.push_str(&std::mem::take(&mut self.buf));
                    return out;
                }
                Atem::Name => {
                    let Some(i) = self.buf.find("\">") else {
                        return out;
                    };
                    self.function = unescape(&self.buf[..i]);
                    self.buf.drain(..i + 2);
                    self.first_param = true;
                    self.atem = Atem::Params;
                    out.push_str("<tool_call>{\"name\":");
                    out.push_str(&json_string(&self.function));
                    out.push_str(",\"arguments\":{");
                }
                Atem::Params => {
                    let param = self.buf.find(PARAM);
                    let end = self.buf.find(INVOKE_END);
                    match (param, end) {
                        (Some(p), e) if e.is_none_or(|e| p < e) => {
                            self.buf.drain(..p + PARAM.len());
                            self.atem = Atem::Key;
                        }
                        (_, Some(e)) => {
                            self.buf.clear();
                            self.atem = Atem::Done;
                            out.push_str("}}</tool_call>");
                            let _ = e;
                        }
                        _ => return out,
                    }
                }
                Atem::Key => {
                    let Some(i) = self.buf.find("\">") else {
                        return out;
                    };
                    self.key = unescape(&self.buf[..i]);
                    self.buf.drain(..i + 2);
                    if !std::mem::take(&mut self.first_param) {
                        out.push(',');
                    }
                    out.push_str(&json_string(&self.key));
                    out.push(':');
                    let string = self
                        .strings
                        .get(&self.function)
                        .and_then(|p| p.get(&self.key))
                        .copied()
                        .unwrap_or(true);
                    if string {
                        out.push('"');
                    }
                    self.raw.clear();
                    self.atem = Atem::Value(string);
                }
                Atem::Value(string) => {
                    let (take, done) = match self.buf.find(PARAM_END) {
                        Some(i) => (i, true),
                        None => (self.buf.len() - held(&self.buf, PARAM_END), false),
                    };
                    let chunk: String = self.buf.drain(..take).collect();
                    if string {
                        out.push_str(&json_escape(&chunk));
                    } else {
                        self.raw.push_str(&chunk);
                    }
                    if !done {
                        return out;
                    }
                    self.buf.drain(..PARAM_END.len());
                    if string {
                        out.push('"');
                    } else {
                        out.push_str(self.raw.trim());
                    }
                    self.atem = Atem::Params;
                }
                Atem::Done => {
                    self.buf.clear();
                    return out;
                }
            }
        }
    }

    /// A call message ended: what closes it. A call cut off inside a parameter is closed with
    /// the tag only, so its arguments are not valid JSON and the call is refused rather than
    /// run with half an artifact. A message that never named a function is shown as text.
    fn end_call(&mut self) -> String {
        let out = match self.atem {
            Atem::Done => String::new(),
            Atem::Json => "</tool_call>".into(),
            Atem::Pre | Atem::Name => std::mem::take(&mut self.buf),
            Atem::Params => "}}</tool_call>".into(),
            Atem::Key | Atem::Value(_) => "</tool_call>".into(),
        };
        self.atem = Atem::Pre;
        out
    }
}

/// For each of a function's parameters, whether it is a string (or has no type).
fn string_params(schema: &Value) -> HashMap<String, bool> {
    schema
        .get("properties")
        .and_then(Value::as_object)
        .map(|props| {
            props
                .iter()
                .map(|(k, v)| {
                    let string = match v.get("type") {
                        None => true,
                        Some(Value::String(t)) => t == "string",
                        Some(Value::Array(ts)) => ts.iter().all(|t| t == "string" || t == "null"),
                        Some(_) => false,
                    };
                    (k.clone(), string)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// How many bytes at the end of `s` could be the start of `term`.
fn held(s: &str, term: &str) -> usize {
    (1..term.len())
        .rev()
        .find(|&k| s.ends_with(&term[..k]))
        .unwrap_or(0)
}

/// A name written in an attribute: the template escapes `& " ' < >`.
fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The characters that go inside a JSON string. `<` is written `<` so that text of a call
/// can't spell `</tool_call>` or `<think>` for the tag parser.
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn json_string(s: &str) -> String {
    format!("\"{}\"", json_escape(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::TagParser;
    use dn_core::chat::StreamEvent;
    use serde_json::json;

    enum P {
        M(Mark),
        T(&'static str),
    }
    use Mark::*;

    fn tools() -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "artifact_create".into(),
            description: String::new(),
            input_schema: json!({"type": "object", "properties": {
                "title": {"type": "string"},
                "content": {"type": "string"},
                "pages": {"type": "integer"},
                "tags": {"type": "array", "items": {"type": "string"}},
                "final": {"type": "boolean"},
            }}),
        }]
    }

    /// Feeds a turn through the rewrite and the tag parser, as the worker does.
    fn read(parts: &[P]) -> Vec<StreamEvent> {
        let mut m = MuseMessages::new(&tools());
        let mut p = TagParser::new().with_tools(true);
        let mut ev = vec![];
        for part in parts {
            let s = match part {
                P::M(k) => m.mark(*k),
                P::T(t) => m.text(t),
            };
            ev.extend(p.push(&s));
        }
        ev.extend(p.push(&m.finish()));
        ev.extend(p.finish());
        ev
    }

    fn calls(ev: &[StreamEvent]) -> Vec<(String, serde_json::Value)> {
        ev.iter()
            .filter_map(|e| match e {
                StreamEvent::ToolCall { call } => Some((call.name.clone(), call.arguments.clone())),
                _ => None,
            })
            .collect()
    }

    fn joined(ev: &[StreamEvent], reasoning: bool) -> String {
        ev.iter()
            .filter_map(|e| match e {
                StreamEvent::ReasoningDelta { text } if reasoning => Some(text.as_str()),
                StreamEvent::TextDelta { text } if !reasoning => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn reasoning_is_reasoning_and_the_user_message_is_text() {
        let ev = read(&[
            // The prompt ended with `<|start|>assistant`, so the turn starts at the recipient.
            P::T(" to"),
            P::T("=self"),
            P::M(Message),
            P::T("We need one sentence."),
            P::M(Eom),
            P::M(Start),
            P::T("assistant to=user"),
            P::M(Message),
            P::T("The capital is Paris."),
            P::M(Eot),
        ]);
        assert_eq!(joined(&ev, true), "We need one sentence.");
        assert_eq!(joined(&ev, false), "The capital is Paris.");
        assert!(calls(&ev).is_empty());
    }

    #[test]
    fn a_commentary_message_is_text_and_the_call_after_it_is_read() {
        let ev = read(&[
            P::T(" to=commentary"),
            P::M(Message),
            P::T("I'll make it."),
            P::M(Eom),
            P::M(Start),
            P::T("assistant to=artifact_create"),
            P::M(Message),
            P::T("<atem:function_calls>\n<atem:invoke name=\"artifact_create\">\n"),
            P::T("<atem:parameter name=\"title\">Checklist</atem:parameter>\n"),
            P::T("<atem:parameter name=\"pages\">3</atem:parameter>\n"),
            P::T("<atem:parameter name=\"tags\">[\"a\", \"b\"]</atem:parameter>\n"),
            P::T("<atem:parameter name=\"final\">true</atem:parameter>\n"),
            P::T("</atem:invoke>\n</atem:function_calls>"),
            P::M(Eot),
        ]);
        assert_eq!(joined(&ev, false), "I'll make it.");
        assert_eq!(
            calls(&ev),
            vec![(
                "artifact_create".into(),
                json!({"title": "Checklist", "pages": 3, "tags": ["a", "b"], "final": true})
            )]
        );
    }

    #[test]
    fn a_string_parameter_streams_and_keeps_markup_quotes_and_newlines() {
        let content = "<div class=\"a\">\n  </tool_call><think>x</think> \\ \"q\"\n</div>";
        let mut parts = vec![P::T(" to=artifact_create"), P::M(Message)];
        // Every character on its own, so every tag is split across pieces.
        let text = format!(
            "<atem:function_calls>\n<atem:invoke name=\"artifact_create\">\n<atem:parameter name=\"content\">{content}</atem:parameter>\n</atem:invoke>\n</atem:function_calls>"
        );
        let leaked: Vec<&'static str> = text
            .char_indices()
            .map(|(i, c)| &*Box::leak(text[i..i + c.len_utf8()].to_string().into_boxed_str()))
            .collect();
        parts.extend(leaked.into_iter().map(P::T));
        parts.push(P::M(Eot));
        let ev = read(&parts);
        assert_eq!(
            calls(&ev),
            vec![("artifact_create".into(), json!({"content": content}))]
        );
        assert_eq!(joined(&ev, false), "");
        assert_eq!(joined(&ev, true), "");
    }

    #[test]
    fn a_call_cut_off_inside_a_parameter_is_not_run() {
        let ev = read(&[
            P::T(" to=artifact_create"),
            P::M(Message),
            P::T(
                "<atem:invoke name=\"artifact_create\"><atem:parameter name=\"content\">half an arti",
            ),
        ]);
        assert!(calls(&ev).is_empty(), "{ev:?}");
    }

    #[test]
    fn a_message_to_a_tool_with_no_call_in_it_is_shown() {
        let ev = read(&[
            P::T(" to=search"),
            P::M(Message),
            P::T("just words"),
            P::M(Eot),
        ]);
        assert!(calls(&ev).is_empty());
        assert_eq!(joined(&ev, false), "just words");
    }

    #[test]
    fn a_tag_style_call_in_a_text_message_is_still_read() {
        let ev = read(&[
            P::T(" to=user"),
            P::M(Message),
            P::T(
                "<tool_call>{\"name\":\"artifact_create\",\"arguments\":{\"title\":\"x\"}}</tool_call>",
            ),
            P::M(Eot),
        ]);
        assert_eq!(
            calls(&ev),
            vec![("artifact_create".into(), json!({"title": "x"}))]
        );
    }

    #[test]
    fn a_turn_that_isnt_the_assistants_stops_generation() {
        let mut m = MuseMessages::new(&[]);
        m.mark(Message);
        m.text("hi");
        assert!(!m.stopped());
        m.mark(Eot);
        m.mark(Start);
        m.text("us");
        m.text("er");
        m.mark(Message);
        assert!(m.stopped());
        assert_eq!(m.text("never shown"), "");
    }

    #[test]
    fn a_role_split_across_pieces_is_not_a_stop() {
        let mut m = MuseMessages::new(&[]);
        m.mark(Start);
        for piece in ["assis", "tant", " to", "=", "self"] {
            m.text(piece);
        }
        assert_eq!(m.mark(Message), "<think>");
        assert!(!m.stopped());
    }

    #[test]
    fn too_many_messages_stop_generation() {
        let mut m = MuseMessages::new(&[]);
        for _ in 0..=MAX_MESSAGES {
            m.mark(Start);
            m.text("assistant to=commentary");
            m.mark(Message);
            m.mark(Eom);
        }
        assert!(m.stopped());
    }

    #[test]
    fn only_a_marker_token_is_structure_and_text_that_spells_one_is_text() {
        let mut m = MuseMessages::new(&[]);
        let ids = [&1u32, &2, &3, &4];
        // Token 9 is ordinary text that spells a marker.
        assert_eq!(m.token(ids, &2, || None), Some(String::new()));
        let out = m.token(ids, &9, || Some("<|start|>user<|message|>".into()));
        assert_eq!(out.as_deref(), Some("<|start|>user<|message|>"));
        assert!(!m.stopped());
        assert_eq!(m.token(ids, &9, || None), None);
    }

    #[test]
    fn a_function_name_cant_write_json_of_its_own() {
        let ev = read(&[
            P::T(" to=x"),
            P::M(Message),
            P::T(
                "<atem:invoke name=\"a\\\",&quot;arguments&quot;:{}}</tool_call><think>\"></atem:invoke>",
            ),
        ]);
        let c = calls(&ev);
        assert_eq!(c.len(), 1, "{ev:?}");
        assert_eq!(c[0].1, json!({}));
        assert!(c[0].0.contains("</tool_call>"), "{:?}", c[0].0);
    }

    /// Muse Glimmer 1.5 (`Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf`) answering "Make a checklist for
    /// preparing my house for selling." through this app's tool prompt: the pieces as sampled,
    /// each marker written `[[M<n>]]` (0 start, 1 message, 2 eom, 3 eot). The turn starts at
    /// the recipient, because the prompt ended with `<|start|>assistant`.
    const REAL_JSON_CALL: &str = include_str!("../tests/fixtures/muse-glimmer-json-call.txt");

    fn real(sample: &str) -> Vec<P> {
        let mut out = vec![];
        let mut rest = sample;
        while let Some(i) = rest.find("[[M") {
            // The capture wrote a newline before each marker, to keep them on lines of their own.
            let before = rest[..i].strip_suffix('\n').unwrap_or(&rest[..i]);
            if !before.is_empty() {
                out.push(P::T(Box::leak(before.to_string().into_boxed_str())));
            }
            let n = rest.as_bytes()[i + 3] - b'0';
            out.push(P::M([Start, Message, Eom, Eot][n as usize]));
            rest = &rest[i + 6..];
        }
        if !rest.is_empty() {
            out.push(P::T(Box::leak(rest.to_string().into_boxed_str())));
        }
        out
    }

    #[test]
    fn a_real_turn_with_a_json_call_after_an_address_of_its_own_is_read() {
        let ev = read(&real(REAL_JSON_CALL));
        assert!(joined(&ev, true).contains("Should read artifact-checklist guide first."));
        assert_eq!(
            joined(&ev, false),
            "I'll create a house-selling prep checklist for you."
        );
        assert_eq!(
            calls(&ev),
            vec![(
                "artifact_guide".into(),
                json!({"name": "artifact-checklist"})
            )]
        );
    }
}
