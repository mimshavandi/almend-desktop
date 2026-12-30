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
}

impl MistralCalls {
    /// The text for a `[TOOL_CALLS]` token: closes the call before it, if any, and opens
    /// the next one at its name.
    pub fn calls(&mut self) -> String {
        let mut s = self.finish();
        self.at = Where::Name;
        s.push_str("<tool_call>{\"name\":\"");
        s
    }

    /// The text for an `[ARGS]` token: ends the name, starts the arguments.
    pub fn args(&mut self) -> &'static str {
        if self.at == Where::Name {
            self.at = Where::Args;
            "\",\"arguments\":"
        } else {
            ""
        }
    }

    /// Text the model wrote. In a call's name it is escaped for the JSON string it lands in,
    /// so a name can't close the string and write fields of its own; elsewhere it is unchanged.
    pub fn text(&self, s: &str) -> String {
        if self.at == Where::Name {
            s.chars()
                .flat_map(|c| match c {
                    '"' => vec!['\\', '"'],
                    // So a name can't write `</tool_call>` or `<think>` for the readers.
                    '<' => "\\u003c".chars().collect(),
                    '\\' => vec!['\\', '\\'],
                    c if c.is_control() => vec![' '],
                    c => vec![c],
                })
                .collect()
        } else {
            s.into()
        }
    }

    /// The text for one sampled token: the rewrite of a marker (by id), or, for any other
    /// token, `text()` (its decoded text, if any) escaped as the state needs. This is the
    /// worker's dispatch, so tests can drive it with plain ids.
    ///
    /// The arguments are not checked here: a stray `[ARGS]` (ignored outside a name) and text
    /// after the arguments' closing brace stay in the arguments, where the tag parser's JSON
    /// check refuses the call if they make it invalid.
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

    #[test]
    fn args_without_a_call_write_nothing() {
        let mut m = MistralCalls::default();
        assert_eq!(m.args(), "");
        assert_eq!(m.finish(), "");
    }
}
