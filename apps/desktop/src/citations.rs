//! Citation markers in answers (#531).
//!
//! The answer rules teach the model to cite with a source's block id in brackets, like
//! `[S1]`. A model that has no sources can still copy the example and write a marker that
//! points at nothing. A marker is shown only when a source with that id was given to the
//! model in the run: this module drops the others, both while the answer streams and in the
//! text that is stored, with the same rule, so the two never differ.
//!
//! Only `[S<digits>]` markers are checked. Other brackets (`[tool:web_fetch]`, `[M1]`, code,
//! links) are never touched. A marker inside a code block that is written exactly like one
//! (`v[S1]`) is treated like any other: there is no source `S1`, so it goes.

use std::collections::HashSet;

/// Drops `[S<n>]` markers (and one space before them) whose id is not in `given`.
///
/// Text arrives in chunks, so a possible marker is held back until the next character says
/// whether it is one. [`MarkerFilter::finish`] gives back anything still held when the
/// answer ends.
#[derive(Debug)]
pub struct MarkerFilter {
    given: HashSet<String>,
    /// A space seen just before a possible marker: it goes with the marker if that is dropped.
    space: bool,
    /// A possible marker so far: `[`, `[S` or `[S12`.
    held: String,
}

impl MarkerFilter {
    /// `given`: the block ids of the sources the model was given in this run (`S1`, `S2`).
    pub fn new(given: HashSet<String>) -> Self {
        Self {
            given,
            space: false,
            held: String::new(),
        }
    }

    /// Takes the next chunk of the answer; returns what is safe to show now.
    pub fn push(&mut self, chunk: &str) -> String {
        let mut out = String::with_capacity(chunk.len());
        for c in chunk.chars() {
            if self.held.is_empty() {
                match c {
                    '[' => self.held.push('['),
                    ' ' => {
                        // Two spaces in a row: the first can't go with a marker.
                        if self.space {
                            out.push(' ');
                        }
                        self.space = true;
                    }
                    _ => {
                        if std::mem::take(&mut self.space) {
                            out.push(' ');
                        }
                        out.push(c);
                    }
                }
                continue;
            }
            self.held.push(c);
            let rest = &self.held[1..];
            let still_possible = match rest.strip_prefix('S') {
                None => rest.is_empty(),
                Some(digits) => digits.chars().all(|d| d.is_ascii_digit()),
            };
            if still_possible {
                continue;
            }
            if c == ']' && rest.len() > 2 && rest.starts_with('S') {
                // A whole `[S12]`.
                let id = rest[..rest.len() - 1].to_owned();
                if self.given.contains(&id) {
                    if std::mem::take(&mut self.space) {
                        out.push(' ');
                    }
                    out.push_str(&std::mem::take(&mut self.held));
                } else {
                    self.space = false;
                    self.held.clear();
                }
                continue;
            }
            // Not a marker after all: show it as it came.
            if std::mem::take(&mut self.space) {
                out.push(' ');
            }
            // The character that ended it may itself start a marker (`[[S1]`).
            let mut text = std::mem::take(&mut self.held);
            if c == '[' {
                text.pop();
                out.push_str(&text);
                self.held.push('[');
            } else {
                out.push_str(&text);
            }
        }
        out
    }

    /// The answer ended: whatever was held back is not a marker, so it is shown.
    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        if std::mem::take(&mut self.space) {
            out.push(' ');
        }
        out.push_str(&std::mem::take(&mut self.held));
        out
    }
}

/// `text` without the `[S<n>]` markers whose source was not given (see [`MarkerFilter`]).
pub fn strip_unmatched(text: &str, given: &HashSet<String>) -> String {
    let mut f = MarkerFilter::new(given.clone());
    let mut out = f.push(text);
    out.push_str(&f.finish());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn given(ids: &[&str]) -> HashSet<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_marker_with_no_sources_is_dropped_with_its_space() {
        let none = given(&[]);
        assert_eq!(
            strip_unmatched("Fast lookups [S1]. Done [S12].", &none),
            "Fast lookups. Done."
        );
        assert_eq!(strip_unmatched("[S1] first", &none), " first");
    }

    #[test]
    fn a_marker_for_a_given_source_stays() {
        let s1 = given(&["S1"]);
        assert_eq!(
            strip_unmatched("Yes [S1], but not [S2].", &s1),
            "Yes [S1], but not."
        );
    }

    #[test]
    fn other_brackets_are_left_alone() {
        let none = given(&[]);
        for t in [
            "see [tool:web_fetch] and [M1]",
            "a [link](https://example.org) and [S] and [Sx] and [S1x]",
            "list[0] and [",
            "[[S",
        ] {
            assert_eq!(strip_unmatched(t, &none), t, "{t}");
        }
        assert_eq!(strip_unmatched("[[S1]", &none), "[");
    }

    #[test]
    fn chunks_give_the_same_result_as_the_whole_text() {
        let text = "One [S1] two [S2]. Three [tool:x] [S3 and [S";
        let allowed = given(&["S2"]);
        let whole = strip_unmatched(text, &allowed);
        // Every way of cutting the text in two.
        for cut in 0..=text.len() {
            if !text.is_char_boundary(cut) {
                continue;
            }
            let mut f = MarkerFilter::new(allowed.clone());
            let mut out = f.push(&text[..cut]);
            out.push_str(&f.push(&text[cut..]));
            out.push_str(&f.finish());
            assert_eq!(out, whole, "cut at {cut}");
        }
        // One character at a time.
        let mut f = MarkerFilter::new(allowed);
        let mut out = String::new();
        for c in text.chars() {
            out.push_str(&f.push(&c.to_string()));
        }
        out.push_str(&f.finish());
        assert_eq!(out, whole);
    }

    #[test]
    fn a_marker_cut_off_at_the_end_is_shown_as_written() {
        let mut f = MarkerFilter::new(given(&[]));
        assert_eq!(f.push("end [S1"), "end");
        assert_eq!(f.finish(), " [S1");
    }
}
