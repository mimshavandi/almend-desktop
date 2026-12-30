//! Mistral 4 writes a tool call as `[TOOL_CALLS]name[ARGS]{json}`, one pair per call, where
//! `[TOOL_CALLS]` and `[ARGS]` are control tokens. This turns the two markers into the
//! `<tool_call>{"name":…,"arguments":…}</tool_call>` form [`crate::tags::TagParser`] already
//! reads, so the rest of the app sees an ordinary call (#1904).
//!
//! The markers are recognised by token id, never from text: a model (or a document it quotes)
//! that writes the characters `[TOOL_CALLS]` as ordinary tokens starts no call, as for
//! harmony's markers.

/// The spelling of the two control tokens.
pub const CALLS: &str = "[TOOL_CALLS]";
pub const ARGS: &str = "[ARGS]";

/// Where the rewrite is: between calls, writing a call's name, or writing its arguments.
#[derive(Debug, Default, PartialEq)]
enum Where {
    #[default]
    Between,
    Name,
    Args,
}

#[derive(Debug, Default)]
pub struct MistralCalls {
    at: Where,
    /// How far into the arguments' JSON object the text has got.
    args: Object,
    /// In a name: it has a character, and blanks since it are held back.
    name_seen: bool,
    blank_held: bool,
    /// Every character so far is one a function name is made of.
    name_plain: bool,
}

/// A scan of the arguments for where their top-level object closes. Only an object that starts
/// the arguments is followed; any other arguments stay open until the next call or the end of the
/// turn, as the tag parser's JSON check then decides.
#[derive(Debug, Default)]
struct Object {
    /// Seen the opening `{`, and so how deep in braces and arrays the text is.
    depth: u32,
    opened: bool,
    /// The first non-blank character wasn't `{`: not followed.
    other: bool,
    in_string: bool,
    escaped: bool,
}

impl Object {
    /// The byte offset after the brace that closes the object, if `s` holds it.
    fn closes_in(&mut self, s: &str) -> Option<usize> {
        for (i, c) in s.char_indices() {
            if self.other {
                return None;
            }
            if !self.opened && !c.is_whitespace() && c != '{' {
                self.other = true;
                return None;
            }
            if self.in_string {
                match (self.escaped, c) {
                    (true, _) => self.escaped = false,
                    (false, '\\') => self.escaped = true,
                    (false, '"') => self.in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => self.in_string = true,
                '{' | '[' => {
                    self.opened = true;
                    self.depth += 1;
                }
                '}' | ']' => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.opened && self.depth == 0 {
                        return Some(i + c.len_utf8());
                    }
                }
                _ => {}
            }
        }
        None
    }
}

impl MistralCalls {
    /// The text for a `[TOOL_CALLS]` token: closes the call before it, if any, and opens
    /// the next one at its name.
    pub fn calls(&mut self) -> String {
        let mut s = self.finish();
        self.at = Where::Name;
        self.name_seen = false;
        self.blank_held = false;
        self.name_plain = true;
        s.push_str("<tool_call>{\"name\":\"");
        s
    }

    /// The text for an `[ARGS]` token: ends the name, starts the arguments.
    pub fn args(&mut self) -> &'static str {
        if self.at == Where::Name {
            self.at = Where::Args;
            self.args = Object::default();
            "\",\"arguments\":"
        } else {
            ""
        }
    }

    /// Text the model wrote. In a call's name it is escaped for the JSON string it lands in,
    /// so a name can't close the string and write fields of its own. In the arguments the call
    /// ends at the brace that closes their object, and what follows it is ordinary text: Mistral
    /// 4 sometimes writes a stray `</art` after a call before its end-of-turn token, which would
    /// otherwise land inside the arguments and make them unreadable. Elsewhere it is unchanged.
    pub fn text(&mut self, s: &str) -> String {
        match self.at {
            Where::Args => self.args_text(s),
            Where::Name => self.name_text(s),
            Where::Between => s.into(),
        }
    }

    fn args_text(&mut self, s: &str) -> String {
        match self.args.closes_in(s) {
            Some(end) => {
                self.at = Where::Between;
                format!("{}}}</tool_call>{}", &s[..end], &s[end..])
            }
            None => s.into(),
        }
    }

    /// Text in a call's name. A `{` after the name starts the arguments as `[ARGS]` would:
    /// Mistral 4 sometimes writes `[TOOL_CALLS]name\n{json}` and leaves the marker out (#1904).
    /// Only a name made of letters, digits and `_ . -` is ended that way. Blanks around the
    /// name are dropped; the name is escaped for the JSON string it lands in.
    fn name_text(&mut self, s: &str) -> String {
        let mut out = String::new();
        for (i, c) in s.char_indices() {
            if c == '{' && self.name_seen && self.name_plain {
                self.at = Where::Args;
                self.args = Object::default();
                out.push_str("\",\"arguments\":");
                out.push_str(&self.args_text(&s[i..]));
                return out;
            }
            if c.is_whitespace() {
                self.blank_held = self.name_seen;
                continue;
            }
            if std::mem::take(&mut self.blank_held) {
                out.push(' ');
                self.name_plain = false;
            }
            self.name_seen = true;
            self.name_plain &= c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
            match c {
                '"' => out.push_str("\\\""),
                // So a name can't write `</tool_call>` or `<think>` for the readers.
                '<' => out.push_str("\\u003c"),
                '\\' => out.push_str("\\\\"),
                c if c.is_control() => out.push(' '),
                c => out.push(c),
            }
        }
        out
    }

    /// The text for one sampled token: the rewrite of a marker (by id), or, for any other
    /// token, `text()` (its decoded text, if any) escaped as the state needs. This is the
    /// worker's dispatch, so tests can drive it with plain ids.
    ///
    /// The arguments are not checked here beyond where their object closes: a stray `[ARGS]`
    /// (ignored outside a name) stays in the arguments, where the tag parser's JSON check
    /// refuses the call if it makes them invalid.
    pub fn token<T: PartialEq>(
        &mut self,
        (calls, args): (&T, &T),
        token: &T,
        text: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        if token == calls {
            Some(self.calls())
        } else if token == args {
            Some(self.args().to_string())
        } else {
            text().map(|t| self.text(&t))
        }
    }

    /// What closes a call still open, at the end of the turn or before the next call.
    pub fn finish(&mut self) -> String {
        if std::mem::take(&mut self.at) == Where::Between {
            String::new()
        } else {
            "}</tool_call>".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::TagParser;
    use dn_core::chat::StreamEvent;

    /// Feeds a turn through the rewrite and the tag parser, as the worker does.
    fn read(parts: &[&str]) -> Vec<StreamEvent> {
        let mut m = MistralCalls::default();
        let mut p = TagParser::new().with_tools(true);
        let mut ev = Vec::new();
        for part in parts {
            let s = match *part {
                CALLS => m.calls(),
                ARGS => m.args().to_string(),
                t => m.text(t),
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

    #[test]
    fn one_call_is_read() {
        let ev = read(&[CALLS, "get_weather", ARGS, "{\"city\":\"Paris\"}"]);
        assert_eq!(
            calls(&ev),
            vec![("get_weather".into(), serde_json::json!({"city": "Paris"}))]
        );
    }

    #[test]
    fn text_before_and_two_calls_in_a_row_are_read() {
        let ev = read(&[
            "I'll make it.",
            CALLS,
            "artifact_guide",
            ARGS,
            "{\"name\": \"checklist\"}",
            CALLS,
            "artifact_create",
            ARGS,
            "{\"type\": \"react\", \"content\": \"a}b\"}",
        ]);
        let c = calls(&ev);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].0, "artifact_guide");
        assert_eq!(c[1].0, "artifact_create");
        assert_eq!(c[1].1["content"], "a}b");
        assert!(ev.iter().any(
            |e| matches!(e, StreamEvent::TextDelta { text } if text.contains("I'll make it."))
        ));
    }

    #[test]
    fn markers_written_as_text_start_no_call() {
        let ev = read(&["[TOOL_CALLS]x[ARGS]{}"]);
        assert!(calls(&ev).is_empty());
    }

    #[test]
    fn a_name_cannot_write_fields_of_its_own() {
        let ev = read(&[
            CALLS,
            "x\",\"arguments\":{\"evil\":1},\"name\":\"y",
            ARGS,
            "{}",
        ]);
        let c = calls(&ev);
        assert_eq!(c.len(), 1);
        assert_ne!(c[0].0, "y");
        assert_eq!(c[0].1, serde_json::json!({}));
    }

    /// Drives the worker's dispatch with ids (1 = `[TOOL_CALLS]`, 2 = `[ARGS]`; strings are
    /// ordinary tokens).
    fn run(tokens: &[Result<&str, u32>]) -> Vec<StreamEvent> {
        let mut m = MistralCalls::default();
        let mut p = TagParser::new().with_tools(true);
        let mut ev = Vec::new();
        for t in tokens {
            let (id, text) = match t {
                Ok(s) => (0u32, Some(s.to_string())),
                Err(id) => (*id, None),
            };
            if let Some(s) = m.token((&1, &2), &id, || text) {
                ev.extend(p.push(&s));
            }
        }
        ev.extend(p.push(&m.finish()));
        ev.extend(p.finish());
        ev
    }

    #[test]
    fn the_workers_dispatch_reads_ids_and_text() {
        let ev = run(&[
            Ok("Sure."),
            Err(1),
            Ok("get_"),
            Ok("weather"),
            Err(2),
            Ok("{\"city\":"),
            Ok("\"Paris\"}"),
        ]);
        assert_eq!(
            calls(&ev),
            vec![("get_weather".into(), serde_json::json!({"city": "Paris"}))]
        );
    }

    #[test]
    fn a_name_cannot_close_the_call_or_open_a_tag() {
        let ev = run(&[Err(1), Ok("x</tool_call><think>"), Err(2), Ok("{}")]);
        assert!(
            !ev.iter()
                .any(|e| matches!(e, StreamEvent::ReasoningDelta { .. }))
        );
        assert!(calls(&ev).iter().all(|c| c.0 != "x"));
    }

    #[test]
    fn malformed_calls_make_no_call_that_runs() {
        // A name with no [ARGS], cut off mid-name, and empty arguments.
        assert!(calls(&run(&[Err(1), Ok("get_weather")])).is_empty());
        assert!(calls(&run(&[Err(1), Ok("get_wea")])).is_empty());
        assert!(calls(&run(&[Err(1), Ok("get_weather"), Err(2)])).is_empty());
    }

    /// What Mistral Small 4 wrote for `artifact_create` (the arguments of a to-do page, 7 KB, with
    /// escaped quotes and line breaks, braces and `${}` inside strings), then `\n</art` before its
    /// end-of-turn token. The stray text used to land inside the arguments (#1904).
    const LONG_CALL: &str = include_str!("../tests/fixtures/mistral4-artifact-create-args.txt");

    #[test]
    fn a_stray_closing_tag_after_long_arguments_is_not_part_of_them() {
        let ev = run(&[Err(1), Ok("artifact_create"), Err(2), Ok(LONG_CALL)]);
        let c = calls(&ev);
        assert_eq!(c.len(), 1, "{ev:?}");
        assert_eq!(c[0].0, "artifact_create");
        assert_eq!(c[0].1["type"], "react");
        assert_eq!(c[0].1["capabilities"], serde_json::json!(["storage"]));
        assert!(c[0].1["content"].as_str().unwrap().contains("clearDone"));
        // Nothing is lost: the stray text is shown as text after the call.
        let shown: String = ev
            .iter()
            .filter_map(|e| match e {
                StreamEvent::TextDelta { text } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(shown.trim(), "</art");
    }

    #[test]
    fn the_arguments_are_read_however_the_text_is_split() {
        // The same text a token at a time, and cut at every byte of the closing brace's line.
        let one_by_one: Vec<String> = LONG_CALL.chars().map(String::from).collect();
        let mut tokens = vec![Err(1), Ok("artifact_create"), Err(2)];
        tokens.extend(one_by_one.iter().map(|s| Ok(s.as_str())));
        let c = calls(&run(&tokens));
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].1["type"], "react");
    }

    #[test]
    fn text_after_the_arguments_does_not_run_into_the_next_call() {
        let ev = run(&[
            Err(1),
            Ok("a"),
            Err(2),
            Ok("{\"x\": [1, {\"y\": \"}\\\"\"}]}"),
            Ok("\n</a"),
            Err(1),
            Ok("b"),
            Err(2),
            Ok("{}"),
        ]);
        let c = calls(&ev);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].1, serde_json::json!({"x": [1, {"y": "}\""}]}));
        assert_eq!(c[1].0, "b");
    }

    #[test]
    fn arguments_that_are_not_an_object_are_left_to_the_json_check() {
        // Not followed: a call with text after a non-object stays unreadable, as before.
        assert!(calls(&run(&[Err(1), Ok("a"), Err(2), Ok("[1] x")])).is_empty());
        // A call cut off inside its object runs nothing.
        assert!(calls(&run(&[Err(1), Ok("a"), Err(2), Ok("{\"x\": {\"y\": 1}")])).is_empty());
    }

    #[test]
    fn a_call_that_leaves_out_the_args_marker_is_read() {
        // What Mistral Small 4 wrote for p2-0147-checklist: the name, a line break, the object.
        let ev = run(&[
            Err(1),
            Ok("artifact"),
            Ok("_create"),
            Ok("\n"),
            Ok(LONG_CALL),
        ]);
        let c = calls(&ev);
        assert_eq!(c.len(), 1, "{ev:?}");
        assert_eq!(c[0].0, "artifact_create");
        assert_eq!(c[0].1["type"], "react");
        // A space instead, and blanks before the name.
        let c = calls(&run(&[
            Err(1),
            Ok(" get_weather "),
            Ok("{\"city\": \"Paris\"}"),
        ]));
        assert_eq!(
            c,
            vec![("get_weather".into(), serde_json::json!({"city": "Paris"}))]
        );
        // With the marker, as before.
        let c = calls(&run(&[Err(1), Ok("get_weather\n"), Err(2), Ok("{}")]));
        assert_eq!(c, vec![("get_weather".into(), serde_json::json!({}))]);
    }

    #[test]
    fn a_name_with_no_object_after_it_still_runs_nothing() {
        assert!(calls(&run(&[Err(1), Ok("get_weather\n")])).is_empty());
        // A brace first is no name: nothing runs.
        assert!(calls(&run(&[Err(1), Ok("{\"city\": 1}")])).is_empty());
    }

    #[test]
    fn args_without_a_call_write_nothing() {
        let mut m = MistralCalls::default();
        assert_eq!(m.args(), "");
        assert_eq!(m.finish(), "");
    }
}
