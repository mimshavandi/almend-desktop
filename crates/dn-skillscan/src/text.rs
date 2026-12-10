//! Text helpers: paragraphs, line numbers, and evidence that can't carry control or bidi
//! characters into a report or the UI.

/// Most characters of a match kept as evidence (upstream's `matched_text[:200]`).
pub const MAX_EVIDENCE_CHARS: usize = 200;
/// Most characters of context around a match (upstream's `MAX_FINDING_CONTEXT_CHARS`).
pub const MAX_CONTEXT_CHARS: usize = 1_000;
/// Lines of context on each side of a match (upstream's `get_context`).
const CONTEXT_LINES: usize = 3;

/// Upstream's `LOGICAL_LINE_BREAK` characters (common.py); `\r\n` counts as one break.
fn is_line_break(c: char) -> bool {
    matches!(
        c,
        '\r' | '\n' | '\u{0b}' | '\u{0c}' | '\u{1c}'
            ..='\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

/// The byte length of the line break at `i`, if one starts there.
fn break_len(text: &str, i: usize) -> Option<usize> {
    let rest = &text[i..];
    if rest.starts_with("\r\n") {
        return Some(2);
    }
    rest.chars()
        .next()
        .filter(|&c| is_line_break(c))
        .map(char::len_utf8)
}

/// Byte ranges of paragraphs: text between two line breaks with only spaces or tabs between
/// them (upstream's `_paragraph_ranges`). A text with no such boundary is one range.
pub fn paragraphs(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < text.len() {
        let Some(first) = break_len(text, i) else {
            i += text[i..].chars().next().map_or(1, char::len_utf8);
            continue;
        };
        let mut j = i + first;
        while j < text.len() && matches!(text.as_bytes()[j], b' ' | b'\t') {
            j += 1;
        }
        if let Some(second) = (j < text.len()).then(|| break_len(text, j)).flatten() {
            ranges.push((start, i));
            start = j + second;
            i = start;
        } else {
            i += first;
        }
    }
    ranges.push((start, text.len()));
    ranges
}

/// Where each line starts, built once per file so a finding's line and context cost a
/// binary search, not a pass over the file. `\n`, a lone `\r` and `\r\n` each end a line.
pub struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    i += 2;
                    starts.push(i);
                }
                b'\r' | b'\n' => {
                    i += 1;
                    starts.push(i);
                }
                _ => i += 1,
            }
        }
        Self { text, starts }
    }

    /// 0-based index of the line holding byte offset `at`.
    fn index(&self, at: usize) -> usize {
        self.starts.partition_point(|&s| s <= at).saturating_sub(1)
    }

    /// 1-based line of byte offset `at`.
    pub fn line_of(&self, at: usize) -> usize {
        self.index(at) + 1
    }

    /// Line `i`'s text without its line break.
    fn line(&self, i: usize) -> &'a str {
        let end = self.starts.get(i + 1).copied().unwrap_or(self.text.len());
        self.text[self.starts[i]..end].trim_end_matches(['\r', '\n'])
    }

    /// Up to [`CONTEXT_LINES`] lines on each side of the line holding byte offset `at`,
    /// cleaned and cut to [`MAX_CONTEXT_CHARS`] around the match's line.
    pub fn context(&self, at: usize) -> String {
        let line = self.index(at);
        let from = line.saturating_sub(CONTEXT_LINES);
        let to = (line + CONTEXT_LINES + 1).min(self.starts.len());
        let mut joined = String::new();
        let mut before = 0;
        for i in from..to {
            if i > from {
                joined.push('\n');
            }
            if i == line {
                before = joined.chars().count();
            }
            // A very long line can't make the context unbounded.
            let l = self.line(i);
            let cut = l
                .char_indices()
                .nth(4 * MAX_CONTEXT_CHARS)
                .map_or(l.len(), |(b, _)| b);
            joined.push_str(&l[..cut]);
        }
        let total = joined.chars().count();
        if total <= MAX_CONTEXT_CHARS {
            return clean(&joined, MAX_CONTEXT_CHARS, true);
        }
        let start = before
            .saturating_sub(MAX_CONTEXT_CHARS / 2)
            .min(total - MAX_CONTEXT_CHARS);
        let window: String = joined.chars().skip(start).take(MAX_CONTEXT_CHARS).collect();
        clean(&window, MAX_CONTEXT_CHARS, true)
    }
}

/// Characters that hide or reorder text: bidi controls, zero-width and other invisible
/// format characters.
pub fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}' | '\u{00AD}' | '\u{180E}'
        | '\u{E0000}'..='\u{E007F}')
}

/// `s` without control or hidden characters (newlines and tabs kept when `keep_lines`),
/// cut to `max` characters with an ellipsis.
pub fn clean(s: &str, max: usize, keep_lines: bool) -> String {
    let mut out = String::new();
    let mut n = 0;
    for c in s.chars() {
        let keep = (keep_lines && (c == '\n' || c == '\t')) || !(c.is_control() || is_hidden(c));
        if !keep {
            continue;
        }
        if n == max {
            out.pop();
            out.push('…');
            return out;
        }
        out.push(c);
        n += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paragraphs_split_on_blank_lines_only() {
        let t = "one\ntwo\n\nthree\r\n \t\r\nfour";
        let p: Vec<&str> = paragraphs(t).iter().map(|&(a, b)| &t[a..b]).collect();
        assert_eq!(p, ["one\ntwo", "three", "four"]);
        assert_eq!(paragraphs("single"), [(0, 6)]);
        let u = "a\u{2028}\u{2028}b";
        let p: Vec<&str> = paragraphs(u).iter().map(|&(a, b)| &u[a..b]).collect();
        assert_eq!(p, ["a", "b"]);
    }

    #[test]
    fn line_numbers() {
        let t = "a\r\nb\rc\nd";
        let l = Lines::new(t);
        assert_eq!(l.line_of(0), 1);
        assert_eq!(l.line_of(3), 2);
        assert_eq!(l.line_of(5), 3);
        assert_eq!(l.line_of(7), 4);
        assert_eq!(l.context(5), "a\nb\nc\nd");
    }

    #[test]
    fn evidence_is_cleaned_and_capped() {
        assert_eq!(
            clean("a\u{202E}b\u{200B}c\u{1b}[0m\nd", 50, false),
            "abc[0md"
        );
        assert_eq!(clean("a\nb", 50, true), "a\nb");
        let long = clean(&"x".repeat(300), MAX_EVIDENCE_CHARS, false);
        assert_eq!(long.chars().count(), MAX_EVIDENCE_CHARS);
        assert!(long.ends_with('…'));
        assert_eq!(clean("abc", 3, false), "abc");
    }

    #[test]
    fn context_is_bounded() {
        let t = format!("{}\nmatch here\n{}", "y".repeat(5000), "z".repeat(5000));
        let at = t.find("match").unwrap();
        let c = Lines::new(&t).context(at);
        assert!(c.chars().count() <= MAX_CONTEXT_CHARS);
        assert!(c.contains("match here"));
    }
}
