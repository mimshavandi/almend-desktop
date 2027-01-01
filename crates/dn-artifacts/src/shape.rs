//! The shape of a page a model changes (#2048). A fix that saves the wrong kind of text as the
//! page (plain JavaScript as an `html` artifact, a whole HTML document as a `react` component)
//! shows the code as text, and nothing reports an error. These checks refuse such a change when
//! the model makes it (the old text had the shape and the new text lost it), with a message that says what to write instead. They are text searches,
//! not parses: a refused call costs one retry.

use crate::error::{ArtifactError, Result};
use dn_core::artifact::ArtifactType;

/// A fix that removes more than this share of a page's lines is refused.
const MAX_REMOVED_SHARE: usize = 60;
/// Pages shorter than this are not checked for the share removed (a small page may change a lot).
const MIN_LINES_FOR_SHARE: usize = 30;

fn refuse<T>(why: String) -> Result<T> {
    Err(ArtifactError::ShapeRefused(why))
}

/// Refuses `new` as the text of the page of an artifact of type `ty` that held `old`. Only `html`
/// and `react` are checked; every other type is accepted.
pub(crate) fn check_page_shape(ty: &ArtifactType, old: &str, new: &str) -> Result<()> {
    match ty {
        ArtifactType::Html => {
            if has_element(old) && !has_element(new) {
                return refuse(
                    "This page would be only JavaScript or have no HTML in it. An html artifact \
                     is a page: put the code in a <script> tag inside it. Call artifact_update \
                     on the lines you read, or write the whole page."
                        .into(),
                );
            }
        }
        ArtifactType::React => {
            let head = new.trim_start().to_ascii_lowercase();
            let old_head = old.trim_start().to_ascii_lowercase();
            let is_page = |h: &str| h.starts_with("<!doctype html") || h.starts_with("<html");
            if is_page(&head) && !is_page(&old_head) {
                return refuse(
                    "This artifact is react, so its file is a component, not a whole HTML page. \
                     It can't become an html page by a fix. Keep the component, or create a new \
                     html artifact if you need one."
                        .into(),
                );
            }
            if exports_default(old) && !exports_default(new) {
                return refuse(
                    "This react page would have no default export. Keep `export default` on the \
                     component that is shown (for example `export default function App() {…}`)."
                        .into(),
                );
            }
        }
        _ => return Ok(()),
    }
    check_share_removed(old, new)
}

fn check_share_removed(old: &str, new: &str) -> Result<()> {
    let before = old.lines().count();
    let after = new.lines().count();
    if before < MIN_LINES_FOR_SHARE || after >= before {
        return Ok(());
    }
    let removed = before - after;
    if removed * 100 > before * MAX_REMOVED_SHARE {
        return refuse(format!(
            "This would remove {removed} of {before} lines (the page would be {after} lines). To \
             change most of the page, call artifact_create for a new artifact; otherwise change \
             only the wrong part with artifact_update."
        ));
    }
    Ok(())
}

/// Whether the text has an HTML element once scripts, styles and comments are taken out.
fn has_element(text: &str) -> bool {
    let rest = strip_blocks(text);
    let b = rest.as_bytes();
    (0..b.len().saturating_sub(1)).any(|i| b[i] == b'<' && starts_element(&rest[i + 1..]))
}

/// `s` (the text after a `<`) starts a tag name that ends the way a tag's name does, so `i<n;`
/// is not an element and `<p>` and `<canvas id=…>` are.
fn starts_element(s: &str) -> bool {
    if s.as_bytes()
        .get(..8)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"!doctype"))
    {
        return true;
    }
    let b = s.as_bytes();
    let name = b
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || **c == b'-' || **c == b':')
        .count();
    name > 0
        && b[0].is_ascii_alphabetic()
        && b.get(name)
            .is_none_or(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/')
}

/// `text` without `<script>…</script>`, `<style>…</style>` and `<!-- … -->`. An open block that
/// never closes is dropped to the end.
fn strip_blocks(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &lower[i..];
        let (close, skip) = if rest.starts_with("<script") && tag_ends_name(rest, 7) {
            ("</script", true)
        } else if rest.starts_with("<style") && tag_ends_name(rest, 6) {
            ("</style", true)
        } else if rest.starts_with("<!--") {
            ("-->", true)
        } else {
            ("", false)
        };
        if skip {
            match rest.find(close) {
                Some(at) => {
                    let after = i + at + close.len();
                    i = lower[after..]
                        .find('>')
                        .map_or(text.len(), |g| after + g + 1);
                    if close == "-->" {
                        i = after;
                    }
                }
                None => i = text.len(),
            }
            continue;
        }
        let ch = text[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn tag_ends_name(s: &str, at: usize) -> bool {
    s.as_bytes()
        .get(at)
        .is_none_or(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/')
}

/// Whether the module has a default export: `export default …` or `export { X as default }`.
fn exports_default(text: &str) -> bool {
    let mut lines = text.lines();
    while let Some(l) = lines.next() {
        let l = l.trim_start();
        if l.starts_with("export default") {
            return true;
        }
        if l.starts_with("export {") || l.starts_with("export{") {
            // The list may run over several lines: read up to its closing brace.
            let mut list = l.to_owned();
            while !list.contains('}') {
                let Some(next) = lines.next() else { break };
                list.push(' ');
                list.push_str(next.trim());
            }
            if list
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(" as default")
            {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn long(n: usize) -> String {
        (0..n).map(|i| format!("<p>{i}</p>\n")).collect()
    }

    /// The Snake game's v2 from #2048: plain JavaScript saved as the whole page.
    const SNAKE_V2: &str = "const canvas = document.getElementById('c');\nconst ctx = canvas.getContext('2d');\nlet dir = 1;\nfunction tick() { if (dir < 2) { dir++; } }\nsetInterval(tick, 100);\n";
    /// Its v1: a page with a script that throws.
    const SNAKE_V1: &str = "<!doctype html>\n<html><body><canvas id=\"c\" width=\"200\" height=\"200\"></canvas>\n<script>\nconst ctx = document.getElementById('c').getContext('2d');\nctx.nothere.x = 1;\n</script></body></html>\n";

    #[test]
    fn bare_javascript_is_not_an_html_page() {
        let e = check_page_shape(&ArtifactType::Html, SNAKE_V1, SNAKE_V2).unwrap_err();
        assert!(e.to_string().contains("only JavaScript"), "{e}");
    }

    #[test]
    fn the_failing_page_itself_is_a_page() {
        check_page_shape(&ArtifactType::Html, "", SNAKE_V1).unwrap();
    }

    #[test]
    fn a_page_of_only_a_script_block_is_refused() {
        assert!(
            check_page_shape(&ArtifactType::Html, "<p>x</p>", "<script>run()</script>").is_err()
        );
        assert!(
            check_page_shape(
                &ArtifactType::Html,
                "<p>x</p>",
                "<style>p{}</style><!-- <p>x</p> -->"
            )
            .is_err()
        );
    }

    #[test]
    fn markup_after_a_script_counts() {
        check_page_shape(&ArtifactType::Html, "", "<script>run()</script>\n<p>hi</p>").unwrap();
        check_page_shape(&ArtifactType::Html, "", "<SCRIPT>a<b</SCRIPT><DIV>x</DIV>").unwrap();
    }

    #[test]
    fn a_comparison_in_script_text_is_not_an_element() {
        assert!(
            check_page_shape(&ArtifactType::Html, "<p>x</p>", "for (let i=0;i<n;i++) {}").is_err()
        );
    }

    #[test]
    fn react_keeps_its_default_export_and_is_not_an_html_page() {
        let ok = "export default function App() { return <p/>; }\n";
        check_page_shape(&ArtifactType::React, ok, ok).unwrap();
        check_page_shape(&ArtifactType::React, ok, "export { App as default };\n").unwrap();
        check_page_shape(
            &ArtifactType::React,
            ok,
            "function App() {}\nexport {\n  App as default,\n  helper\n};\n",
        )
        .unwrap();
        check_page_shape(
            &ArtifactType::React,
            ok,
            "export {\r\n  App as default\r\n}\r\n",
        )
        .unwrap();
        let e = check_page_shape(
            &ArtifactType::React,
            ok,
            "function App() { return <p/>; }\n",
        )
        .unwrap_err();
        assert!(e.to_string().contains("default export"), "{e}");
        let e = check_page_shape(&ArtifactType::React, ok, SNAKE_V1).unwrap_err();
        assert!(e.to_string().contains("not a whole HTML page"), "{e}");
    }

    #[test]
    fn a_fix_that_removes_most_of_the_lines_is_refused_with_the_counts() {
        let old = long(180);
        let new = long(40);
        let e = check_page_shape(&ArtifactType::Html, &old, &new).unwrap_err();
        assert!(
            e.to_string()
                .contains("remove 140 of 180 lines (the page would be 40 lines)"),
            "{e}"
        );
        assert!(
            e.to_string().contains("artifact_create for a new artifact"),
            "{e}"
        );
        assert!(
            e.to_string()
                .contains("only the wrong part with artifact_update"),
            "{e}"
        );
        check_page_shape(&ArtifactType::Html, &old, &long(100)).unwrap();
        // A short page may change a lot, and a small page may grow.
        check_page_shape(&ArtifactType::Html, &long(10), "<p>x</p>").unwrap();
        check_page_shape(&ArtifactType::Html, &long(10), &long(300)).unwrap();
        // A page with Windows line ends counts its lines the same way.
        let crlf_old = old.replace('\n', "\r\n");
        let crlf_new = new.replace('\n', "\r\n");
        assert!(check_page_shape(&ArtifactType::Html, &crlf_old, &crlf_new).is_err());
    }

    #[test]
    fn text_with_non_ascii_after_a_less_than_sign_does_not_panic() {
        for bad in ["x<aéééé", "<ü€€€€€€€€", "a<bé…é…é…", "<!doctypé ééé", "<é"]
        {
            let _ = check_page_shape(&ArtifactType::Html, "<p>x</p>", bad);
            let _ = check_page_shape(&ArtifactType::Html, bad, "<p>x</p>");
        }
    }

    #[test]
    fn a_doctype_is_an_element_in_any_case() {
        check_page_shape(&ArtifactType::Html, "<p>x</p>", "<!DocType html>").unwrap();
    }

    #[test]
    fn text_that_never_had_the_shape_is_left_alone() {
        check_page_shape(&ArtifactType::Html, "plain", "other plain").unwrap();
        check_page_shape(&ArtifactType::React, "plain", "other plain").unwrap();
    }

    #[test]
    fn other_types_are_not_checked() {
        check_page_shape(&ArtifactType::Svg, "<svg/>", "no markup").unwrap();
    }
}
