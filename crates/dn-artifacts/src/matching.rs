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

/// Several lines of `new_str` already in the page outside the replaced span: at least this many
/// distinct ones, and at least half of its distinct lines.
pub(crate) const REPEATS_MIN_LINES: usize = 8;
/// `new_str` that is this share of the page, replacing a span that is at most [`SMALL_SPAN`] of
/// it, and at least [`SIZE_JUMP_MIN_CHARS`] long, holds the page.
const SIZE_JUMP_SHARE: f64 = 0.7;
const SMALL_SPAN: f64 = 0.4;
const SIZE_JUMP_MIN_CHARS: usize = 2_000;

/// A line worth comparing: at least 16 characters and 6 letters or digits, so braces, `return;`
/// and rules of dashes never count.
fn worth(l: &str) -> bool {
    l.chars().count() >= 16 && l.chars().filter(|c| c.is_alphanumeric()).count() >= 6
}

/// The name a line declares at the start of a line (no indent), if it looks like a declaration
/// in a language that writes them there: `function X`, `class X`, `const X`, `def X`, `fn X`...
fn declared_name(line: &str) -> Option<&str> {
    const KEYWORDS: [&str; 12] = [
        "function",
        "class",
        "const",
        "let",
        "var",
        "def",
        "fn",
        "struct",
        "enum",
        "interface",
        "type",
        "trait",
    ];
    if line.starts_with(char::is_whitespace) {
        return None;
    }
    let mut words = line
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .filter(|w| !w.is_empty());
    let mut first = words.next()?;
    // `export`, `default`, `async`, `pub` come before the keyword.
    while matches!(first, "export" | "default" | "async" | "pub" | "public") {
        first = words.next()?;
    }
    // A declaration of code has a parameter list, a body, an assignment or a colon at the end;
    // prose ("let me know") and data ("type: bar") do not.
    let code = line.contains(['(', '{', '=']) || line.trim_end().ends_with(':');
    KEYWORDS
        .contains(&first)
        .then(|| words.next())
        .flatten()
        .filter(|_| code)
}

/// Why applying `new` in place of `text[start..end]` would put page text in twice, if it would:
/// any of several signals, none tied to a language or an artifact.
/// 1. At least [`REPEATS_MIN_LINES`] of its distinct real lines, and half or more of them, are
///    lines the page has outside the replaced span.
/// 2. It declares (at the start of a line) a name that the page declares outside the span.
/// 3. It holds both the first and the last real lines of the page, which the span does not cover.
/// 4. It is most of the page's size, replaces only a small part, and a fifth or more of its real
///    lines (at least two) are lines the page already has.
pub(crate) fn repeats_page(text: &str, start: usize, end: usize, new: &str) -> Option<String> {
    let (before, after) = (&text[..start], &text[end..]);
    let outside: std::collections::HashSet<&str> = before
        .lines()
        .chain(after.lines())
        .map(str::trim)
        .filter(|l| worth(l))
        .collect();
    let distinct: std::collections::HashSet<&str> =
        new.lines().map(str::trim).filter(|l| worth(l)).collect();
    let repeated = distinct.iter().filter(|l| outside.contains(*l)).count();
    if repeated >= REPEATS_MIN_LINES && repeated * 2 >= distinct.len() {
        return Some(format!(
            "has {repeated} of its {} lines already in the page outside old_str",
            distinct.len()
        ));
    }
    let outside_decl: std::collections::HashSet<&str> = before
        .lines()
        .chain(after.lines())
        .filter_map(declared_name)
        .collect();
    if let Some(name) = new
        .lines()
        .filter_map(declared_name)
        .find(|n| outside_decl.contains(n))
    {
        return Some(format!(
            "declares `{name}`, which the page already declares outside old_str"
        ));
    }
    let real = |l: &&str| worth(l.trim());
    let first = text.lines().find(real).map(str::trim);
    let last = text.lines().rev().find(real).map(str::trim);
    if let (Some(first), Some(last)) = (first, last)
        && first != last
        && !text[start..end]
            .lines()
            .any(|l| l.trim() == first || l.trim() == last)
        && new.lines().any(|l| l.trim() == first)
        && new.lines().any(|l| l.trim() == last)
    {
        return Some("holds the page's own first and last lines (it is the whole page)".into());
    }
    let page = text.chars().count().max(1);
    let (n, span) = (new.chars().count(), text[start..end].chars().count());
    if n >= SIZE_JUMP_MIN_CHARS
        && n as f64 >= SIZE_JUMP_SHARE * page as f64
        && span as f64 <= SMALL_SPAN * page as f64
        // New text built onto a page (a chunked build) shares nothing with it; a page sent
        // again does.
        && repeated >= 2
        && repeated * 5 >= distinct.len()
    {
        return Some(format!(
            "is {n} characters, most of the page ({page}), while old_str is only {span}"
        ));
    }
    None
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

    fn page(n: usize) -> String {
        (0..n)
            .map(|i| format!("  const value{i} = compute({i}) + offset;\n"))
            .collect()
    }

    #[test]
    fn each_signal_refuses_what_it_names_and_edits_pass() {
        let text = format!(
            "import x from \"x\";\n{}export default function App() {{\n  return null;\n}}\n",
            page(30)
        );
        let span = |t: &str| {
            let s = text.find(t).unwrap();
            (s, s + t.len())
        };
        // 1. Many lines the page already has.
        let (s, e) = span("  const value3 = compute(3) + offset;\n");
        assert!(
            repeats_page(&text, s, e, &text)
                .unwrap()
                .contains("already in the page")
        );
        // 2. A second declaration of a name the page declares, with other lines.
        assert!(
            repeats_page(&text, s, e, "function App(props) {\n  return other();\n}\n")
                .unwrap()
                .contains("declares `App`")
        );
        // ...but replacing the declaration itself is an edit.
        let (s2, e2) = span("export default function App() {\n  return null;\n}\n");
        assert_eq!(
            repeats_page(
                &text,
                s2,
                e2,
                "export default function App() {\n  return 1;\n}\n"
            ),
            None
        );
        // 3. The page's first and last real lines in a new_str that replaces the middle.
        let both = "import x from \"x\";\nconst middle = changed(everything);\nexport default function App() {\n  return null;\n}\n";
        let why = repeats_page(&text, s, e, both);
        assert!(why.is_some(), "{why:?}");
        // 4. A big new_str for a small span.
        let fresh = (0..80)
            .map(|i| format!("  const fresh{i} = build({i}, other);\n"))
            .collect::<String>();
        let big = format!(
            "{fresh}{}",
            (5..30)
                .map(|i| format!("  const value{i} = compute({i}) + offset;\n"))
                .collect::<String>()
        );
        assert!(
            repeats_page(&text, s, e, &big)
                .unwrap()
                .contains("most of the page")
        );
        // ...but the same size of new text that shares nothing with the page is a chunked
        // build, not a repeat.
        assert_eq!(repeats_page(&text, s, e, &fresh), None);
        // 2 again: prose and data that start with a keyword are not declarations.
        let prose = "page one\nlet me know what you think\ntype: bar\n";
        let (ps, pe) = (prose.len(), prose.len());
        assert_eq!(
            repeats_page(prose, ps, pe, "let me know when\ntype: foo\n"),
            None
        );
        // Edits: a new function sharing braces and a return, a small replacement, and a
        // moderately larger one.
        let (a, b) = span("  return null;\n");
        assert_eq!(
            repeats_page(&text, a, b, "  return value3 + value4;\n"),
            None
        );
        assert_eq!(
            repeats_page(
                &text,
                s,
                e,
                "  const value3 = compute(3) * offset;\n  const added = more();\n"
            ),
            None
        );
        let new_fn = "function helper(a) {\n  const total = sum(a, offset);\n  return null;\n}\n";
        assert_eq!(repeats_page(&text, a, b, new_fn), None);
        // Short lines, braces and rules never count.
        let braces = "}\n".repeat(30) + &"-".repeat(40) + "\n";
        assert_eq!(repeats_page(&braces, 0, 2, &braces), None);
    }
}
