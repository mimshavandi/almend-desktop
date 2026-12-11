//! Incremental parser for the "harmony" output format gpt-oss writes, as an alternative to
//! [`crate::tags::TagParser`] for models that use it:
//! - `<|channel|>analysis<|message|>…<|end|>` → reasoning;
//! - `<|channel|>final<|message|>…<|return|>` → text (as is a `commentary` message with no
//!   recipient, which is a preamble the model says before a call);
//! - `<|channel|>commentary to=functions.NAME <|constrain|>json<|message|>{json}<|call|>` → a
//!   tool call.
//!
//! Between messages the model writes `<|start|>assistant`, which carries nothing and is skipped.
//! A channel it doesn't know is shown as text, never dropped, and a call whose arguments aren't
//! valid JSON is shown as text too.
//!
//! This is only the reader. Offering a model the tools in harmony's own form, rendering earlier
//! tool results back, and a grammar for the call are separate (#595).

use dn_core::chat::{StreamEvent, ToolCall};

pub const START: &str = "<|start|>";
pub const CHANNEL: &str = "<|channel|>";
pub const MESSAGE: &str = "<|message|>";
pub const END: &str = "<|end|>";
pub const CALL: &str = "<|call|>";
pub const RETURN: &str = "<|return|>";
/// Every marker the parser understands (they are control tokens, invisible unless asked for).
pub const MARKERS: [&str; 6] = [START, CHANNEL, MESSAGE, END, CALL, RETURN];

#[derive(Debug, PartialEq)]
enum State {
    /// Before the first message, or after one ended: text here is shown as is.
    Between,
    /// After `<|start|>`: the role, up to the channel or the message.
    Role,
    /// After `<|channel|>`: the header, up to `<|message|>`.
    Header,
    Body(Kind),
}

#[derive(Debug, PartialEq)]
enum Kind {
    Reasoning,
    Text,
    Call(String),
}

#[derive(Debug)]
pub struct HarmonyParser {
    state: State,
    /// Unemitted text (may end in a partial marker).
    buf: String,
    header: String,
    args: String,
    calls: u32,
    /// Parse calls (only when the request offered tools); off, a call is shown as text.
    tools: bool,
}

impl Default for HarmonyParser {
    fn default() -> Self {
        Self::new()
    }
}

impl HarmonyParser {
    pub fn new() -> Self {
        Self {
            state: State::Between,
            buf: String::new(),
            header: String::new(),
            args: String::new(),
            calls: 0,
            tools: true,
        }
    }

    pub fn with_tools(mut self, yes: bool) -> Self {
        self.tools = yes;
        self
    }

    pub fn tool_calls(&self) -> u32 {
        self.calls
    }

    pub fn push(&mut self, chunk: &str) -> Vec<StreamEvent> {
        self.buf.push_str(chunk);
        let mut out = vec![];
        loop {
            let hit = MARKERS
                .iter()
                .filter_map(|m| self.buf.find(m).map(|i| (i, *m)))
                .min_by_key(|(i, _)| *i);
            match hit {
                Some((i, marker)) => {
                    let before: String = self.buf[..i].to_string();
                    self.buf.drain(..i + marker.len());
                    self.emit(&before, &mut out);
                    self.transition(marker, &mut out);
                }
                None => {
                    let keep = MARKERS
                        .iter()
                        .map(|m| partial_suffix(&self.buf, m))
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

    /// Flush at the end of generation. A call cut short is parsed if its JSON is complete.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut out = vec![];
        let rest = std::mem::take(&mut self.buf);
        self.emit(&rest, &mut out);
        if matches!(self.state, State::Body(Kind::Call(_))) {
            self.close(&mut out);
        }
        self.state = State::Between;
        out
    }

    fn emit(&mut self, s: &str, out: &mut Vec<StreamEvent>) {
        if s.is_empty() {
            return;
        }
        match &self.state {
            State::Between => out.push(StreamEvent::TextDelta { text: s.into() }),
            State::Role => {}
            State::Header => self.header.push_str(s),
            State::Body(Kind::Reasoning) => {
                out.push(StreamEvent::ReasoningDelta { text: s.into() })
            }
            State::Body(Kind::Text) => out.push(StreamEvent::TextDelta { text: s.into() }),
            State::Body(Kind::Call(_)) => self.args.push_str(s),
        }
    }

    fn transition(&mut self, marker: &str, out: &mut Vec<StreamEvent>) {
        match marker {
            START => {
                self.close(out);
                self.state = State::Role;
            }
            CHANNEL => {
                self.close(out);
                self.header.clear();
                self.state = State::Header;
            }
            MESSAGE => {
                self.state = match self.state {
                    State::Header => State::Body(self.kind()),
                    // `<|start|>assistant<|message|>`: no channel, so it's the answer.
                    State::Role => State::Body(Kind::Text),
                    _ => return,
                };
                self.args.clear();
            }
            // END, CALL and RETURN each end the message.
            _ => {
                self.close(out);
                self.state = State::Between;
            }
        }
    }

    /// What the header just read says the message is.
    fn kind(&self) -> Kind {
        let mut words = self.header.split_whitespace();
        let channel = words.next().unwrap_or("");
        let recipient = words
            .filter_map(|w| w.strip_prefix("to=functions."))
            .next()
            .map(str::to_owned);
        match (channel, recipient) {
            ("analysis", _) => Kind::Reasoning,
            (_, Some(name)) if self.tools => Kind::Call(name),
            _ => Kind::Text,
        }
    }

    fn close(&mut self, out: &mut Vec<StreamEvent>) {
        let State::Body(Kind::Call(name)) = std::mem::replace(&mut self.state, State::Between)
        else {
            return;
        };
        let raw = std::mem::take(&mut self.args);
        let args = if raw.trim().is_empty() {
            Some(serde_json::json!({}))
        } else {
            serde_json::from_str(raw.trim()).ok()
        };
        match args {
            Some(arguments) => {
                self.calls += 1;
                out.push(StreamEvent::ToolCall {
                    call: ToolCall {
                        id: format!("call_{}", self.calls),
                        name,
                        arguments,
                    },
                });
            }
            // Not valid JSON: shown, not dropped.
            None => out.push(StreamEvent::TextDelta {
                text: format!("to=functions.{name} {raw}"),
            }),
        }
    }
}

/// Length of the longest suffix of `s` that is a proper prefix of `marker`.
fn partial_suffix(s: &str, marker: &str) -> usize {
    (1..marker.len().min(s.len() + 1))
        .rev()
        .find(|&n| s.is_char_boundary(s.len() - n) && marker.starts_with(&s[s.len() - n..]))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run_with(p: &mut HarmonyParser, chunks: &[&str]) -> Vec<StreamEvent> {
        let mut out: Vec<StreamEvent> = chunks.iter().flat_map(|c| p.push(c)).collect();
        out.extend(p.finish());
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

    fn run(chunks: &[&str]) -> Vec<StreamEvent> {
        run_with(&mut HarmonyParser::new(), chunks)
    }

    const CALL_TURN: &str = "<|channel|>analysis<|message|>The user wants the time.<|end|>\
        <|start|>assistant<|channel|>commentary to=functions.get_time <|constrain|>json\
        <|message|>{\"tz\":\"UTC\"}<|call|>";

    fn call(id: u32, name: &str, arguments: serde_json::Value) -> StreamEvent {
        StreamEvent::ToolCall {
            call: ToolCall {
                id: format!("call_{id}"),
                name: name.into(),
                arguments,
            },
        }
    }

    #[test]
    fn a_captured_tool_call_is_read() {
        assert_eq!(
            run(&[CALL_TURN]),
            vec![
                StreamEvent::ReasoningDelta {
                    text: "The user wants the time.".into()
                },
                call(1, "get_time", json!({"tz": "UTC"})),
            ]
        );
    }

    #[test]
    fn the_same_turn_split_at_every_character_reads_the_same() {
        let whole = run(&[CALL_TURN]);
        let chars: Vec<String> = CALL_TURN.chars().map(String::from).collect();
        let refs: Vec<&str> = chars.iter().map(String::as_str).collect();
        assert_eq!(run(&refs), whole);
    }

    #[test]
    fn analysis_is_reasoning_and_final_is_text() {
        assert_eq!(
            run(&[
                "<|channel|>analysis<|message|>Think.<|end|><|start|>assistant<|channel|>final<|message|>It is noon.<|return|>"
            ]),
            vec![
                StreamEvent::ReasoningDelta {
                    text: "Think.".into()
                },
                StreamEvent::TextDelta {
                    text: "It is noon.".into()
                },
            ]
        );
    }

    #[test]
    fn a_preamble_is_text_and_two_calls_are_numbered() {
        let out = run(&["<|channel|>commentary<|message|>Checking.<|end|>\
             <|start|>assistant<|channel|>commentary to=functions.a <|constrain|>json<|message|>{}<|call|>\
             <|start|>assistant<|channel|>commentary to=functions.b <|constrain|>json<|message|>{\"x\":1}<|call|>"]);
        assert_eq!(
            out,
            vec![
                StreamEvent::TextDelta {
                    text: "Checking.".into()
                },
                call(1, "a", json!({})),
                call(2, "b", json!({"x": 1})),
            ]
        );
    }

    #[test]
    fn nothing_is_dropped_that_cant_be_read() {
        // Arguments that aren't JSON are shown.
        let out = run(&[
            "<|channel|>commentary to=functions.a <|constrain|>json<|message|>{oops<|call|>",
        ]);
        assert_eq!(
            out,
            vec![StreamEvent::TextDelta {
                text: "to=functions.a {oops".into()
            }]
        );
        // A channel it doesn't know is text.
        let out = run(&["<|channel|>weird<|message|>hello<|end|>"]);
        assert_eq!(
            out,
            vec![StreamEvent::TextDelta {
                text: "hello".into()
            }]
        );
        // Without tools offered, a call is shown as the text it is.
        let mut p = HarmonyParser::new().with_tools(false);
        let out = run_with(
            &mut p,
            &["<|channel|>commentary to=functions.a <|constrain|>json<|message|>{}<|call|>"],
        );
        assert_eq!(out, vec![StreamEvent::TextDelta { text: "{}".into() }]);
        assert_eq!(p.tool_calls(), 0);
    }

    #[test]
    fn a_call_cut_short_is_read_if_its_json_is_complete() {
        let out =
            run(&["<|channel|>commentary to=functions.a <|constrain|>json<|message|>{\"x\":1}"]);
        assert_eq!(out, vec![call(1, "a", json!({"x": 1}))]);
    }
}
