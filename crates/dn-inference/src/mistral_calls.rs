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
                    '\\' => vec!['\\', '\\'],
                    c if c.is_control() => vec![' '],
                    c => vec![c],
                })
                .collect()
        } else {
            s.into()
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

    #[test]
    fn args_without_a_call_write_nothing() {
        let mut m = MistralCalls::default();
        assert_eq!(m.args(), "");
        assert_eq!(m.finish(), "");
    }
}
