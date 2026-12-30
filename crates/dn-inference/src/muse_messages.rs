//! Muse Glimmer writes a turn as messages, each addressed to a recipient:
//! `<|start|>assistant to=RECIPIENT<|message|>text<|eom|>` (more follows) or `<|eot|>` (the turn
//! ends). `to=self` is its reasoning, `to=commentary` and `to=user` are text for the person, and
//! any other recipient is a tool call.
//!
//! This turns that into the `<think>…</think>` and `<tool_call>{"name":…,"arguments":…}</tool_call>`
//! form [`crate::tags::TagParser`] already reads, as [`crate::mistral_calls`] does for Mistral 4,
//! so the rest of the app sees ordinary reasoning, text and calls (#1926).
//!
//! The app's tool prompt asks for `<tool_call>` calls, and that is what the model writes, in two
//! shapes seen on the real model (tests/fixtures/muse-glimmer-checklist-turns.txt): a message to
//! `to=tool_call>` holding the call's JSON, with no `<|message|>` before it, and a message to
//! the tool's own name holding `<tool_call>` tags. Its native `<atem:…>` calls are not read: the
//! template's tool prompt isn't offered, so the model isn't asked for them.
//!
//! The four markers are recognised by token id only: text the model writes that spells
//! `<|start|>` starts nothing. A message that is not the assistant's, or more than
//! [`MAX_MESSAGES`] messages in one turn, stops generation.

pub const START: &str = "<|start|>";
pub const MESSAGE: &str = "<|message|>";
pub const EOM: &str = "<|eom|>";
pub const EOT: &str = "<|eot|>";
/// The spellings of the four markers, in the order of [`Mark`].
pub const MARKERS: [&str; 4] = [START, MESSAGE, EOM, EOT];

/// Most messages in one turn: reasoning, a few notes before a call, and the call.
pub const MAX_MESSAGES: u32 = 12;

const TOOL_OPEN: &str = "<tool_call>";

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
    /// Addressed to a tool: what it holds is decided by its first characters.
    Call(Call),
}

#[derive(Debug, PartialEq)]
enum Call {
    /// Nothing but blanks yet.
    Undecided(String),
    /// A JSON call, `{"name":…}`: wrapped in `<tool_call>` tags.
    Json,
    /// Already in `<tool_call>` tags: passed through.
    Tags,
    /// Anything else is shown as text.
    Plain,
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

#[derive(Debug)]
pub struct MuseMessages {
    at: Where,
    header: String,
    messages: u32,
    stopped: bool,
}

impl Default for MuseMessages {
    fn default() -> Self {
        Self::new()
    }
}

impl MuseMessages {
    pub fn new() -> Self {
        Self {
            // The prompt ends with `<|start|>assistant`: the model writes the recipient.
            at: Where::Header,
            header: String::new(),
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
                let open = if kind == Kind::Reasoning {
                    "<think>"
                } else {
                    ""
                };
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
        match &mut self.at {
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
                // them (`to=tool_call>\n{"name":…}`), so a `{` after an address starts the
                // message.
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
            Where::Body(Kind::Reasoning | Kind::Text) => s.into(),
            Where::Body(Kind::Call(call)) => match call {
                Call::Json | Call::Tags | Call::Plain => s.into(),
                Call::Undecided(held) => {
                    held.push_str(s);
                    let first = held.trim_start();
                    if first.is_empty() {
                        return String::new();
                    }
                    let (next, open) = if first.starts_with('{') {
                        (Call::Json, TOOL_OPEN)
                    } else if first.starts_with(TOOL_OPEN) || TOOL_OPEN.starts_with(first) {
                        if first.len() < TOOL_OPEN.len() {
                            // `<tool_c` so far: not yet known to be the tag.
                            return String::new();
                        }
                        (Call::Tags, "")
                    } else {
                        (Call::Plain, "")
                    };
                    let mut out = open.to_string();
                    out.push_str(&std::mem::take(held));
                    self.at = Where::Body(Kind::Call(next));
                    out
                }
            },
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
            Some(_) => Kind::Call(Call::Undecided(String::new())),
        })
    }

    fn end_message(&mut self) -> String {
        match std::mem::replace(&mut self.at, Where::Between) {
            Where::Body(Kind::Reasoning) => "</think>".into(),
            Where::Body(Kind::Call(Call::Json)) => "</tool_call>".into(),
            // A message to a tool that never said what it was: shown.
            Where::Body(Kind::Call(Call::Undecided(held))) => held,
            _ => String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::TagParser;
    use dn_core::chat::StreamEvent;
    use serde_json::json;

    enum P {
        M(Mark),
        T(String),
    }
    use Mark::*;

    fn t(s: &str) -> P {
        P::T(s.into())
    }

    /// Feeds a turn through the rewrite and the tag parser, as the worker does.
    fn read(parts: &[P]) -> Vec<StreamEvent> {
        let mut m = MuseMessages::new();
        let mut p = TagParser::new().with_tools(true);
        let mut ev = vec![];
        for part in parts {
            let s = match part {
                P::M(k) => m.mark(*k),
                P::T(x) => m.text(x),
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

    /// Muse Glimmer 1.5 (`Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf`) answering "Make a checklist for
    /// preparing my house for selling." through this app's tool prompt, three turns one after
    /// another (the tool guide, the artifact, the reply), as sampled: every marker is written
    /// `[[M<n>]]` on a line of its own (0 start, 1 message, 2 eom, 3 eot, which ends a turn).
    /// A turn starts at its recipient, because the prompt ended with `<|start|>assistant`.
    const REAL: &str = include_str!("../tests/fixtures/muse-glimmer-checklist-turns.txt");

    /// One of the real turns as the pieces the worker would hand over, cut into 7-character
    /// chunks so no tag or marker's neighbour lines up with a piece.
    fn real(turn: usize) -> Vec<P> {
        let sample = REAL.split("[[M3]]").nth(turn).unwrap();
        let mut out = vec![];
        let mut rest = sample;
        let chunks = |text: &str, out: &mut Vec<P>| {
            let chars: Vec<char> = text.chars().collect();
            for c in chars.chunks(7) {
                out.push(P::T(c.iter().collect()));
            }
        };
        while let Some(i) = rest.find("[[M") {
            // The capture wrote a newline before each marker, to keep them on lines of their own.
            let before = rest[..i].strip_suffix('\n').unwrap_or(&rest[..i]);
            chunks(before, &mut out);
            let n = rest.as_bytes()[i + 3] - b'0';
            out.push(P::M([Start, Message, Eom, Eot][n as usize]));
            rest = &rest[i + 6..];
        }
        chunks(rest, &mut out);
        out
    }

    #[test]
    fn a_real_guide_turn_is_reasoning_text_and_a_json_call_with_no_message_marker() {
        let ev = read(&real(0));
        assert!(joined(&ev, true).contains("Should read artifact-checklist guide first."));
        assert_eq!(
            joined(&ev, false).trim(),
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

    #[test]
    fn a_real_artifact_turn_reads_the_call_in_tags_after_the_tools_own_name() {
        let ev = read(&real(1));
        assert!(joined(&ev, true).len() > 1000);
        assert!(joined(&ev, false).starts_with("I'll build you a house-selling prep checklist"));
        let c = calls(&ev);
        assert_eq!(c.len(), 1, "{ev:?}");
        assert_eq!(c[0].0, "artifact_create");
        let content = c[0].1["content"].as_str().unwrap();
        assert!(content.starts_with("import { useEffect"), "{content:.80}");
        assert!(content.contains("type=\"checkbox\""));
    }

    #[test]
    fn a_real_reply_turn_is_text_after_reasoning() {
        let ev = read(&real(2));
        assert!(joined(&ev, true).starts_with("The artifact was created successfully."));
        assert!(joined(&ev, false).starts_with("Your house-selling prep checklist is ready."));
        assert!(calls(&ev).is_empty());
    }

    #[test]
    fn a_real_turn_cut_off_inside_the_call_is_not_run() {
        // The capture's last turn stops at its call; cutting the artifact turn short stands in
        // for a turn that ran out of tokens.
        let mut parts = real(1);
        parts.truncate(parts.len() - 40);
        let ev = read(&parts);
        assert!(calls(&ev).is_empty(), "{ev:?}");
    }

    #[test]
    fn a_role_split_across_pieces_is_not_a_stop() {
        let mut m = MuseMessages::new();
        m.mark(Start);
        for piece in ["assis", "tant", " to", "=", "self"] {
            m.text(piece);
        }
        assert_eq!(m.mark(Message), "<think>");
        assert!(!m.stopped());
    }

    #[test]
    fn a_turn_that_isnt_the_assistants_stops_generation() {
        let mut m = MuseMessages::new();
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
    fn too_many_messages_stop_generation() {
        let mut m = MuseMessages::new();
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
        let mut m = MuseMessages::new();
        let ids = [&1u32, &2, &3, &4];
        assert_eq!(m.token(ids, &2, || None), Some(String::new()));
        // Token 9 is ordinary text that spells a marker.
        let out = m.token(ids, &9, || Some("<|start|>user<|message|>".into()));
        assert_eq!(out.as_deref(), Some("<|start|>user<|message|>"));
        assert!(!m.stopped());
        assert_eq!(m.token(ids, &9, || None), None);
    }

    #[test]
    fn a_message_to_a_tool_with_no_call_in_it_is_shown() {
        let ev = read(&[t(" to=search"), P::M(Message), t("just words"), P::M(Eot)]);
        assert!(calls(&ev).is_empty());
        assert_eq!(joined(&ev, false), "just words");
    }

    #[test]
    fn a_message_that_ends_before_it_says_what_it_is_is_shown() {
        let ev = read(&[t(" to=search"), P::M(Message), t("<tool_c"), P::M(Eot)]);
        assert_eq!(joined(&ev, false), "<tool_c");
    }

    #[test]
    fn a_tag_call_in_a_text_message_is_still_read() {
        let ev = read(&[
            t(" to=user"),
            P::M(Message),
            t(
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
    fn reasoning_text_cant_make_a_call() {
        let ev = read(&[
            t(" to=self"),
            P::M(Message),
            t("<tool_call>{\"name\":\"x\",\"arguments\":{}}</tool_call>"),
            P::M(Eot),
        ]);
        assert!(calls(&ev).is_empty(), "{ev:?}");
    }
}
