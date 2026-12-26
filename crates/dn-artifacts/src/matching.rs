//! How `artifact_update` finds its `old_str` (ADR-0004 Amendment, the match ladder).
//!
//! Three rungs, tried in order, each accepted only when it finds exactly one place:
//! 1. exact text;
//! 2. whole lines, ignoring indentation and trailing whitespace;
//! 3. the same text with typographic quotes, dashes and no-break spaces written plainly.
//!
//! No similarity scoring ever accepts a match: a slip that is not one of these is an error,
//! and the error names the nearest real lines so the next call can copy them exactly.

/// Where `old_str` is in the text, as a byte range, and how it was found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Found {
    /// The range to replace, and `new_str` as it must be written there.
    One {
        start: usize,
        end: usize,
        new_str: String,
        how: Rung,
    },
    None,
    Many(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rung {
    Exact,
    Lines,
    Quotes,
}

impl Rung {
    /// What to tell the model when a rung below `Exact` matched.
    pub(crate) fn note(self) -> Option<&'static str> {
        match self {
            Self::Exact => None,
            Self::Lines => Some(
                "`old_str` matched once the indentation and trailing spaces were ignored, and \
                 the replacement was indented to fit. Copy lines exactly next time (artifact_view \
                 shows them).",
            ),
            Self::Quotes => Some(
                "`old_str` matched once curly quotes, long dashes and no-break spaces were \
                 written plainly. Copy lines exactly next time (artifact_view shows them).",
            ),
        }
    }
}

pub(crate) fn find(text: &str, old: &str, new: &str) -> Found {
    match exact(text, old) {
        Hits::One(at) => {
            return Found::One {
                start: at,
                end: at + old.len(),
                new_str: new.to_owned(),
                how: Rung::Exact,
            };
        }
        Hits::Many(n) => return Found::Many(n),
        Hits::None => {}
    }
    match lines(text, old, new) {
        Found::None => {}
        other => return other,
    }
    quotes(text, old, new)
}

enum Hits {
    None,
    One(usize),
    Many(usize),
}

/// Occurrences of `needle`, overlapping ones included (`"aa"` in `"aaa"` is two).
fn exact(hay: &str, needle: &str) -> Hits {
    let (mut first, mut count, mut start) = (None, 0, 0);
    while let Some(i) = hay[start..].find(needle) {
        let at = start + i;
        first.get_or_insert(at);
        count += 1;
        start = at + hay[at..].chars().next().map_or(1, char::len_utf8);
        if start > hay.len() {
            break;
        }
    }
    match (count, first) {
        (0, _) => Hits::None,
        (1, Some(at)) => Hits::One(at),
        _ => Hits::Many(count),
    }
}

/// The whole-line rung. `old` is taken as complete lines (one trailing newline is allowed);
/// a fragment of a line is not matched here.
fn lines(text: &str, old: &str, new: &str) -> Found {
    let old_body = old.strip_suffix('\n').unwrap_or(old);
    let old_lines: Vec<&str> = old_body.split('\n').collect();
    // A blank `old_str` has nothing to anchor on.
    if old_lines.iter().all(|l| l.trim().is_empty()) {
        return Found::None;
    }
    let spans = line_spans(text);
    let k = old_lines.len();
    if k > spans.len() {
        return Found::None;
    }
    let want: Vec<&str> = old_lines.iter().map(|l| l.trim()).collect();
    let hits: Vec<usize> = (0..=spans.len() - k)
        .filter(|&i| (0..k).all(|j| text[spans[i + j].0..spans[i + j].1].trim() == want[j]))
        .collect();
    match hits.as_slice() {
        [] => Found::None,
        [i] => {
            let (start, end) = (spans[*i].0, spans[*i + k - 1].1);
            // The indentation of the first non-blank line, as the model wrote it and as it is.
            let first = old_lines
                .iter()
                .position(|l| !l.trim().is_empty())
                .unwrap_or(0);
            let said = indent_of(old_lines[first]);
            let have = indent_of(&text[spans[*i + first].0..spans[*i + first].1]);
            let mut replacement = reindent(new, said, have);
            if old.ends_with('\n') {
                // The span stops before the last newline, so the new text must too.
                replacement = replacement
                    .strip_suffix('\n')
                    .unwrap_or(&replacement)
                    .to_owned();
            }
            Found::One {
                start,
                end,
                new_str: replacement,
                how: Rung::Lines,
            }
        }
        many => Found::Many(many.len()),
    }
}

/// `(start, end)` byte ranges of the lines of `text`, without their `\n`.
fn line_spans(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, b) in text.bytes().enumerate() {
        if b == b'\n' {
            out.push((start, i));
            start = i + 1;
        }
    }
    out.push((start, text.len()));
    out
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// `new` with the indentation the model assumed (`said`) swapped for the real one (`have`) on
/// every line that starts with it. A line that doesn't start with it is left alone.
fn reindent(new: &str, said: &str, have: &str) -> String {
    if said == have {
        return new.to_owned();
    }
    // The page is indented deeper than the model said: every line of the new text goes in by
    // the same amount, whatever its own indentation is (a block can change depth too).
    if let Some(extra) = have.strip_prefix(said) {
        return new
            .split('\n')
            .map(|l| {
                if l.trim().is_empty() {
                    l.to_owned()
                } else {
                    format!("{extra}{l}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    new.split('\n')
        .map(|l| match l.strip_prefix(said) {
            Some(rest) if !l.trim().is_empty() => format!("{have}{rest}"),
            _ => l.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The quote rung: curly quotes, long dashes, ellipsis and no-break spaces are the plain
/// characters a model types. One character stays one character, so offsets line up.
fn plain(c: char) -> char {
    match c {
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' => '\'',
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{2033}' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2212}' => '-',
        '\u{00A0}' | '\u{2007}' | '\u{202F}' => ' ',
        c => c,
    }
}

fn quotes(text: &str, old: &str, new: &str) -> Found {
    let plain_text: String = text.chars().map(plain).collect();
    let plain_old: String = old.chars().map(plain).collect();
    if plain_text == text && plain_old == old {
        return Found::None;
    }
    // Both strings changed char for char, so a byte offset in one is a char index in both.
    let at = match exact(&plain_text, &plain_old) {
        Hits::None => return Found::None,
        Hits::Many(n) => return Found::Many(n),
        Hits::One(at) => at,
    };
    let char_at = plain_text[..at].chars().count();
    let char_len = plain_old.chars().count();
    let start: usize = text.chars().take(char_at).map(char::len_utf8).sum();
    let end = start
        + text[start..]
            .chars()
            .take(char_len)
            .map(char::len_utf8)
            .sum::<usize>();
    Found::One {
        start,
        end,
        new_str: new.to_owned(),
        how: Rung::Quotes,
    }
}

/// How many lines the nearest-lines hint shows at most, and how long each is cut.
const NEAR_LINES: usize = 4;
const NEAR_CHARS: usize = 200;

/// An update whose `new_str` has at least this many distinct lines that are already in the text
/// outside the replaced span, and at least half of its distinct lines, repeats the page.
pub(crate) const REPEATS_MIN_LINES: usize = 8;

/// Of `new`'s distinct lines worth comparing (at least 16 characters, at least 6 letters or
/// digits, so braces, `return;` and rules of dashes never count), how many are already a line of
/// `before` or `after` (the text on each side of the replaced span), and how many there are.
/// `Some((repeated, of))` when that is a repeat of the page: [`REPEATS_MIN_LINES`] or more, and
/// half or more of them. Not tied to a language or an artifact.
pub(crate) fn repeats_page(before: &str, after: &str, new: &str) -> Option<(usize, usize)> {
    let worth =
        |l: &str| l.chars().count() >= 16 && l.chars().filter(|c| c.is_alphanumeric()).count() >= 6;
    let outside: std::collections::HashSet<&str> = before
        .lines()
        .chain(after.lines())
        .map(str::trim)
        .filter(|l| worth(l))
        .collect();
    let distinct: std::collections::HashSet<&str> =
        new.lines().map(str::trim).filter(|l| worth(l)).collect();
    let repeated = distinct.iter().filter(|l| outside.contains(*l)).count();
    (repeated >= REPEATS_MIN_LINES && repeated * 2 >= distinct.len())
        .then_some((repeated, distinct.len()))
}

/// The real lines of `text` that look most like `old`, numbered, for an error message that says
/// "copy these lines exactly". Empty when nothing shares a word with it.
pub(crate) fn nearest_lines(text: &str, old: &str) -> String {
    let words = |s: &str| -> std::collections::BTreeSet<String> {
        s.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.chars().count() > 1)
            .map(str::to_lowercase)
            .collect()
    };
    let wanted: Vec<_> = old
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(words)
        .collect();
    if wanted.is_empty() {
        return String::new();
    }
    let mut scored: Vec<(f32, usize, &str)> = text
        .split('\n')
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty())
        .filter_map(|(i, l)| {
            let w = words(l);
            let best = wanted
                .iter()
                .map(|o| {
                    let both = o.intersection(&w).count() as f32;
                    let all = o.union(&w).count() as f32;
                    if all == 0.0 { 0.0 } else { both / all }
                })
                .fold(0.0, f32::max);
            (best > 0.0).then_some((best, i + 1, l))
        })
        .collect();
    // Best first; a tie goes to the earlier line.
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.truncate(NEAR_LINES);
    scored.sort_by_key(|s| s.1);
    scored
        .iter()
        .map(|(_, n, l)| {
            let cut: String = l.chars().take(NEAR_CHARS).collect();
            format!("{n}: {cut}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn applied(text: &str, old: &str, new: &str) -> Option<(String, Rung)> {
        match find(text, old, new) {
            Found::One {
                start,
                end,
                new_str,
                how,
            } => Some((
                format!("{}{}{}", &text[..start], new_str, &text[end..]),
                how,
            )),
            _ => None,
        }
    }

    #[test]
    fn a_quote_slip_that_fits_two_places_is_many_not_one() {
        let text = "say \u{201C}hi\u{201D}\nsay \u{201C}hi\u{201D}\n";
        assert!(matches!(find(text, "say \"hi\"", "x"), Found::Many(2)));
    }

    #[test]
    fn crlf_text_matches_lines_written_with_plain_newlines() {
        let text = "a\r\n  b();\r\nc\r\n";
        let (out, how) = applied(text, "b();", "d();").unwrap();
        assert_eq!(how, Rung::Exact);
        assert_eq!(out, "a\r\n  d();\r\nc\r\n");
        let (out, how) = applied(text, "a\nb();", "a\nd();").unwrap();
        assert_eq!(how, Rung::Lines);
        assert!(out.contains("d();") && !out.contains("b();"), "{out:?}");
    }

    #[test]
    fn tabs_written_as_spaces_match_and_the_new_text_gets_the_page_tabs() {
        let text = "f() {\n\tif (a) {\n\t\tgo();\n\t}\n}\n";
        let old = "    if (a) {\n        go();\n    }";
        let new = "    if (a) {\n        stop();\n    }";
        let (out, how) = applied(text, old, new).unwrap();
        assert_eq!(how, Rung::Lines);
        assert!(out.contains("\tif (a) {"), "{out:?}");
        assert!(out.contains("stop();") && !out.contains("go();"), "{out:?}");
    }

    #[test]
    fn a_block_with_a_blank_line_inside_matches_with_the_blank_line() {
        let text = "  a();\n\n  b();\n";
        let (out, _) = applied(text, "a();\n\nb();", "a();\n\nc();").unwrap();
        assert_eq!(out, "  a();\n\n  c();\n");
    }

    #[test]
    fn a_fragment_of_a_line_is_matched_exactly_or_not_at_all() {
        let text = "color: red; margin: 0;\n";
        let (out, how) = applied(text, "margin: 0", "margin: 4px").unwrap();
        assert_eq!(
            (out.as_str(), how),
            ("color: red; margin: 4px;\n", Rung::Exact)
        );
        // A fragment with a slip does not fall to whole-line matching.
        assert!(applied(text, "margin:  0", "x").is_none());
    }

    #[test]
    fn new_text_at_another_depth_than_old_keeps_the_pages_indentation() {
        let text = "<ul>\n    <li>a</li>\n</ul>\n";
        // The model wrote the line flush left and the replacement flush left, two lines.
        let (out, how) = applied(text, "<li>a</li>", "<li>a</li>\n<li>b</li>").unwrap();
        assert_eq!(how, Rung::Exact);
        let _ = out;
        let (out, how) = applied(text, "<li>a</li> ", "<li>a</li>\n<li>b</li>").unwrap();
        assert_eq!(how, Rung::Lines);
        assert_eq!(out, "<ul>\n    <li>a</li>\n    <li>b</li>\n</ul>\n");
    }

    #[test]
    fn exact_wins_and_is_not_noted() {
        let (out, how) = applied("a\nb\nc", "b", "B").unwrap();
        assert_eq!((out.as_str(), how), ("a\nB\nc", Rung::Exact));
        assert!(how.note().is_none());
    }

    #[test]
    fn an_indentation_slip_matches_one_block_and_the_new_text_is_indented_to_fit() {
        let text = "function go() {\n    if (a) {\n        run();\n    }\n}\n";
        // The model wrote two-space indents.
        let old = "  if (a) {\n    run();\n  }";
        let new = "  if (a) {\n    run();\n    stop();\n  }";
        let (out, how) = applied(text, old, new).unwrap();
        assert_eq!(how, Rung::Lines);
        assert_eq!(
            out,
            "function go() {\n    if (a) {\n      run();\n      stop();\n    }\n}\n"
        );
    }

    #[test]
    fn trailing_spaces_and_a_closing_newline_are_ignored() {
        let (out, how) = applied("x = 1;  \ny = 2;\n", "x = 1;\n", "x = 5;\n").unwrap();
        assert_eq!((out.as_str(), how), ("x = 5;\ny = 2;\n", Rung::Lines));
    }

    #[test]
    fn two_places_are_never_picked_between() {
        let text = "  go();\nrest\n    go();\n";
        assert_eq!(find(text, "go();", "x"), Found::Many(2));
        // Exact finds it twice; no rung below runs.
        // The line rung finds two, so it stops there too.
        assert_eq!(find("  a\n    a\n", "a ", "x"), Found::Many(2));
        assert!(matches!(
            find("  go();\n    go();\n", "go();\n", "x"),
            Found::Many(2)
        ));
    }

    #[test]
    fn inner_whitespace_still_counts() {
        assert_eq!(find("a  b", "a b", "x"), Found::None);
    }

    #[test]
    fn curly_quotes_match_plain_ones() {
        let text = "<p>It\u{2019}s \u{201C}fine\u{201D}</p>";
        let (out, how) = applied(text, "It's \"fine\"", "OK").unwrap();
        assert_eq!((out.as_str(), how), ("<p>OK</p>", Rung::Quotes));
    }

    #[test]
    fn multibyte_text_around_a_quote_match_keeps_its_offsets() {
        let text = "سلام \u{2018}x\u{2019} 👋 end";
        let (out, _) = applied(text, "'x' 👋", "y").unwrap();
        assert_eq!(out, "سلام y end");
    }

    #[test]
    fn nothing_close_enough_is_not_a_match() {
        assert_eq!(find("let total = 1;", "let totl = 1;", "x"), Found::None);
    }

    #[test]
    fn the_nearest_lines_are_real_numbered_lines() {
        let text = "a\nfunction onKey(e) {\n  if (e.key === 'ArrowLeft') go(-1);\n}\nz";
        let near = nearest_lines(text, "if (e.key == \"ArrowLeft\") move(-1)");
        assert!(
            near.contains("3:   if (e.key === 'ArrowLeft') go(-1);"),
            "{near}"
        );
        assert!(!near.contains("1: a"));
        assert_eq!(nearest_lines("abc", "zzz"), "");
    }

    #[test]
    fn a_new_str_is_a_repeat_only_when_most_of_its_real_lines_stay_in_the_page() {
        let before = (0..20)
            .map(|i| format!("  const value{i} = compute({i});"))
            .collect::<Vec<_>>()
            .join("\n");
        let whole = format!("{before}\n  const extra = 1 + 1 + 1;");
        assert_eq!(repeats_page(&before, "", &whole), Some((20, 21)));
        // Short lines, braces and rules never count, however many there are.
        let braces = "}\n".repeat(30) + &"-".repeat(40);
        assert_eq!(repeats_page(&braces, "", &braces), None);
        // Seven shared lines are under the minimum.
        let some = before.lines().take(7).collect::<Vec<_>>().join("\n");
        assert_eq!(repeats_page(&before, "", &some), None);
        // Many shared lines among far more new ones are an edit.
        let mixed = format!(
            "{some}\n{}",
            (0..30)
                .map(|i| format!("  const fresh{i} = build({i}, other);"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert_eq!(repeats_page(&before, "", &mixed), None);
    }
}
