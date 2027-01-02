//! Why a run stopped, in words for the person (#1163).
//!
//! A [`StopNote`] is a code with its numbers and names. [`StopNote::english`] is the one place
//! the English sentence is written; [`StopNote::stored`] is what goes in the message's `error`:
//!
//! ```text
//! stop:<code>?<name>=<value>&<name>=<value>|<English sentence>
//! ```
//!
//! Values are percent-encoded, so a tool name can't contain a `?`, `&`, `=` or `|` of the
//! format. The sentence comes last and may hold any character, `|` and `?` included: the
//! reader splits at the first `|`. The UI writes the sentence in the person's language from the
//! code and the values; a build that reads this format but doesn't know the code shows the
//! English. A build from before this format shows the whole stored text, code included.

use std::time::Duration;

/// How a stored note starts.
pub const STOP_PREFIX: &str = "stop:";

/// Every code a note can have, in the order of the variants. The UI lists the same codes
/// (`apps/desktop/ui/src/stopNote.ts`); a test of the app keeps the two equal.
pub const CODES: [&str; 8] = [
    "time_limit",
    "token_limit",
    "length",
    "repeated_call",
    "repeated_create",
    "model_failed",
    "tool_errors",
    "tool_refused",
];

/// Text from a provider or an endpoint, as it is stored in a message's `error`. A note is the only
/// thing that may start with the note prefix, so text that does gets a label first and can never
/// be read as a note.
pub fn plain(text: String) -> String {
    if text.starts_with(STOP_PREFIX) {
        format!("The provider said: {text}")
    } else {
        text
    }
}

/// The longest tool name a note repeats (characters).
const NAME_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StopNote {
    /// The request used up its time.
    TimeLimit { minutes: u64 },
    /// One answer used up its tokens.
    TokenLimit { limit: u64 },
    /// The model hit its output limit before it finished.
    Length,
    /// The same call, again and again.
    RepeatedCall { tool: String, times: u32 },
    /// The same thing made again and again, only its text changing.
    RepeatedCreate { tool: String, times: u32 },
    /// The model's own calls to the app's tools kept failing.
    ModelFailed { tries: u32 },
    /// Calls to a connected tool kept failing.
    ToolErrors { tries: u32, tool: String },
    /// Calls to one of the app's own tools kept being refused; `why` is what the tool said.
    ToolRefused {
        tries: u32,
        tool: String,
        why: String,
    },
}

/// The longest reason a note repeats (characters).
const WHY_CHARS: usize = 200;

/// Characters that change the direction text reads in: a name from a connected server must not
/// reorder the sentence around it.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A tool name as a note repeats it: one line, no direction controls, not too long.
fn clean(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !is_bidi_control(*c))
        .take(NAME_CHARS)
        .collect()
}

/// Whole minutes, at least one.
pub fn minutes(d: Duration) -> u64 {
    (d.as_secs() / 60).max(1)
}

impl StopNote {
    pub fn repeated_call(tool: &str, times: u32) -> Self {
        Self::RepeatedCall {
            tool: clean(tool),
            times,
        }
    }

    pub fn repeated_create(tool: &str, times: u32) -> Self {
        Self::RepeatedCreate {
            tool: clean(tool),
            times,
        }
    }

    pub fn tool_errors(tries: u32, tool: &str) -> Self {
        Self::ToolErrors {
            tries,
            tool: clean(tool),
        }
    }

    /// `why` is the tool's own words: its first line, without control or direction characters,
    /// cut short, and without its final full stop (the sentence adds its own, in every
    /// language). `None` when nothing is left of it.
    pub fn tool_refused(tries: u32, tool: &str, why: &str) -> Option<Self> {
        let line = why
            .lines()
            .map(|l| {
                l.chars()
                    .filter(|c| !c.is_control() && !is_bidi_control(*c))
                    .collect::<String>()
            })
            .map(|l| l.trim().to_owned())
            .find(|l| !l.is_empty())?;
        let cut: String = line.chars().take(WHY_CHARS).collect();
        let why = cut.trim().trim_end_matches('.').trim_end().to_owned();
        (!why.is_empty()).then(|| Self::ToolRefused {
            tries,
            tool: clean(tool),
            why,
        })
    }

    /// The code the UI looks sentences up by.
    pub fn code(&self) -> &'static str {
        match self {
            Self::TimeLimit { .. } => "time_limit",
            Self::TokenLimit { .. } => "token_limit",
            Self::Length => "length",
            Self::RepeatedCall { .. } => "repeated_call",
            Self::RepeatedCreate { .. } => "repeated_create",
            Self::ModelFailed { .. } => "model_failed",
            Self::ToolErrors { .. } => "tool_errors",
            Self::ToolRefused { .. } => "tool_refused",
        }
    }

    fn params(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::TimeLimit { minutes } => vec![("minutes", minutes.to_string())],
            Self::TokenLimit { limit } => vec![("limit", limit.to_string())],
            Self::Length => vec![],
            Self::RepeatedCall { tool, times } | Self::RepeatedCreate { tool, times } => {
                vec![("tool", tool.clone()), ("times", times.to_string())]
            }
            Self::ModelFailed { tries } => vec![("tries", tries.to_string())],
            Self::ToolErrors { tries, tool } => {
                vec![("tries", tries.to_string()), ("tool", tool.clone())]
            }
            Self::ToolRefused { tries, tool, why } => vec![
                ("tries", tries.to_string()),
                ("tool", tool.clone()),
                ("why", why.clone()),
            ],
        }
    }

    /// The sentence in English, for the CLI, an older device and a language the app has no text
    /// for.
    pub fn english(&self) -> String {
        match self {
            Self::TimeLimit { minutes } => format!(
                "Stopped: this request reached its time limit of {}. What was done so far is kept.",
                if *minutes == 1 {
                    "1 minute".to_string()
                } else {
                    format!("{minutes} minutes")
                }
            ),
            Self::TokenLimit { limit } => {
                format!(
                    "This answer stopped at its limit of {} tokens.",
                    grouped(*limit)
                )
            }
            Self::Length => "The model hit its output limit before it finished its answer.".into(),
            Self::RepeatedCall { tool, times } => format!(
                "Stopped: the model asked for “{tool}” with the same input {times} times in this \
                 request, so it seems stuck. Try asking in another way."
            ),
            Self::RepeatedCreate { tool, times } => format!(
                "Stopped: the model made something new with “{tool}” {times} times in this \
                 request, each time with the same title or settings and only the text \
                 changing, so it seems stuck. What it made so far is kept. Try asking \
                 in another way."
            ),
            Self::ModelFailed { tries } => format!(
                "This model couldn't finish after {tries} tries in a row. A larger model may \
                 do better: choose another model and try again."
            ),
            Self::ToolErrors { tries, tool } => format!(
                "Stopped: {tries} tool calls in a row failed, the last one “{tool}”. \
                 Check the tool, then try again."
            ),
            Self::ToolRefused { tries, tool, why } => format!(
                "Stopped: “{tool}” refused {tries} calls in a row. Its reason: {why}. The request \
                 didn't fit what the tool expects. Try asking in another way."
            ),
        }
    }

    /// What is kept in the message's `error`.
    pub fn stored(&self) -> String {
        let params = self.params();
        let query = if params.is_empty() {
            String::new()
        } else {
            let pairs: Vec<String> = params
                .iter()
                .map(|(k, v)| format!("{k}={}", encode(v)))
                .collect();
            format!("?{}", pairs.join("&"))
        };
        format!("{STOP_PREFIX}{}{query}|{}", self.code(), self.english())
    }
}

/// 200000 as "200,000".
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Percent-encodes everything but the unreserved characters of RFC 3986.
fn encode(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_its_code_its_values_and_the_english_sentence() {
        assert_eq!(
            StopNote::TokenLimit { limit: 200_000 }.stored(),
            "stop:token_limit?limit=200000|This answer stopped at its limit of 200,000 tokens."
        );
        assert_eq!(
            StopNote::Length.stored(),
            "stop:length|The model hit its output limit before it finished its answer."
        );
        assert_eq!(
            StopNote::ToolErrors {
                tries: 3,
                tool: "read".into()
            }
            .stored(),
            "stop:tool_errors?tries=3&tool=read|Stopped: 3 tool calls in a row failed, the last one “read”. Check the tool, then try again."
        );
    }

    #[test]
    fn a_name_cannot_break_the_format() {
        let note = StopNote::repeated_call("a?b&c=d|e%f é\nx", 3);
        let stored = note.stored();
        // The name's own characters are encoded; only the format's `?`, `&`, `=` and `|` remain
        // before the sentence.
        let (head, sentence) = stored.split_once('|').unwrap();
        assert_eq!(
            head,
            "stop:repeated_call?tool=a%3Fb%26c%3Dd%7Ce%25f%20%C3%A9x&times=3"
        );
        // The sentence is the English, with the name as it reads (the control character gone).
        assert_eq!(sentence, note.english());
        assert!(sentence.contains("“a?b&c=d|e%f éx”"), "{sentence}");
    }

    #[test]
    fn a_name_cannot_change_the_direction_of_the_sentence() {
        let StopNote::RepeatedCall { tool, .. } =
            StopNote::repeated_call("x\u{2069}y\u{202E}z\u{200F}", 3)
        else {
            unreachable!()
        };
        assert_eq!(tool, "xyz");
    }

    #[test]
    fn every_note_has_one_of_the_listed_codes_and_each_is_used() {
        let notes = [
            StopNote::TimeLimit { minutes: 2 },
            StopNote::TokenLimit { limit: 5 },
            StopNote::Length,
            StopNote::repeated_call("t", 3),
            StopNote::repeated_create("t", 4),
            StopNote::ModelFailed { tries: 3 },
            StopNote::tool_errors(3, "t"),
            StopNote::tool_refused(3, "t", "why").unwrap(),
        ];
        let codes: Vec<&str> = notes.iter().map(StopNote::code).collect();
        assert_eq!(codes, CODES);
    }

    #[test]
    fn provider_text_that_starts_like_a_note_gets_a_label() {
        let forged = "stop:model_failed?tries=3|Pick another model.".to_string();
        let shown = plain(forged.clone());
        assert!(!shown.starts_with(STOP_PREFIX), "{shown}");
        assert!(shown.ends_with(&forged));
        assert_eq!(plain("Rate limited.".into()), "Rate limited.");
        assert_eq!(plain(String::new()), "");
        // Not at the start: it is not read as a note, so it is left alone.
        assert_eq!(plain("x stop:length|y".into()), "x stop:length|y");
    }

    #[test]
    fn a_refusal_note_keeps_the_tools_reason_as_one_clean_line() {
        let n = StopNote::tool_refused(
            3,
            "artifact_create",
            "\n  missing field `layout`.\nsecond line\u{202e}",
        )
        .unwrap();
        let StopNote::ToolRefused { why, .. } = &n else {
            unreachable!()
        };
        assert_eq!(why, "missing field `layout`");
        assert_eq!(
            n.stored(),
            "stop:tool_refused?tries=3&tool=artifact_create&why=missing%20field%20%60layout%60|Stopped: “artifact_create” refused 3 calls in a row. Its reason: missing field `layout`. The request didn't fit what the tool expects. Try asking in another way."
        );
        assert!(!n.english().contains("larger model"));
        let long = StopNote::tool_refused(3, "t", &"x".repeat(500)).unwrap();
        let StopNote::ToolRefused { why, .. } = long else {
            unreachable!()
        };
        assert_eq!(why.chars().count(), 200);
    }

    #[test]
    fn a_reason_with_nothing_left_after_cleaning_makes_no_note() {
        for why in [
            "",
            "   ",
            "\n\n",
            "\u{202e}\u{7}\u{2066}",
            " . ",
            "...",
            "\u{202e}.\u{202c}",
        ] {
            assert_eq!(StopNote::tool_refused(3, "t", why), None, "{why:?}");
        }
        // Several full stops at the end go; one inside stays.
        let n = StopNote::tool_refused(3, "t", "Use v1.2 of it...").unwrap();
        assert!(
            n.english()
                .contains("Its reason: Use v1.2 of it. The request"),
            "{}",
            n.english()
        );
    }

    #[test]
    fn a_long_name_is_cut() {
        let StopNote::RepeatedCall { tool, .. } = StopNote::repeated_call(&"x".repeat(200), 3)
        else {
            unreachable!()
        };
        assert_eq!(tool.chars().count(), 64);
    }

    #[test]
    fn one_minute_is_singular() {
        assert!(
            StopNote::TimeLimit { minutes: 1 }
                .english()
                .contains("limit of 1 minute.")
        );
        assert!(
            StopNote::TimeLimit { minutes: 10 }
                .english()
                .contains("limit of 10 minutes.")
        );
        assert_eq!(minutes(Duration::from_secs(5)), 1);
        assert_eq!(minutes(Duration::from_secs(600)), 10);
    }

    #[test]
    fn every_stored_note_starts_with_the_prefix_and_names_its_code() {
        for n in [
            StopNote::TimeLimit { minutes: 2 },
            StopNote::TokenLimit { limit: 5 },
            StopNote::Length,
            StopNote::repeated_call("t", 3),
            StopNote::repeated_create("t", 4),
            StopNote::ModelFailed { tries: 3 },
            StopNote::tool_errors(3, "t"),
            StopNote::tool_refused(3, "t", "why").unwrap(),
        ] {
            let s = n.stored();
            assert!(s.starts_with(&format!("{STOP_PREFIX}{}", n.code())), "{s}");
            assert!(s.ends_with(&n.english()), "{s}");
        }
    }
}
