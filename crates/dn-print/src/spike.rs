//! The fixed four-page test document of the verification spike (ADR-0024 A.4).
//!
//! It has what the checks look for: a title and language, a heading outline, a forced page
//! break, a table that has to split across pages with a repeated header, a block that must
//! not split, an internal anchor, an external link, a background colour, an inline SVG and
//! text with accents. Nothing in it loads from outside.

/// The document's title, which the PDF's metadata must carry.
pub const TITLE: &str = "Spike document";
/// Words that must be extractable from the PDF as text.
pub const WORDS: [&str; 3] = ["Lisbon", "Afterword", "Row 60"];
/// The external link's target.
pub const LINK: &str = "https://example.com/spike";

pub fn html() -> String {
    let mut rows = String::new();
    for n in 1..=60 {
        rows.push_str(&format!(
            "<tr><td>Row {n}</td><td>S\u{e3}o Jo\u{e3}o, \u{c9}vora, Zürich</td><td>{}</td></tr>\n",
            n * 7
        ));
    }
    let filler = "A paragraph of ordinary text that wraps over several lines so a page fills up. "
        .repeat(14);
    format!(
        r##"<!doctype html>
<html lang="pt">
<head>
<meta charset="utf-8">
<title>{TITLE}</title>
<style>
@page {{ size: A4; margin: 20mm; }}
html {{ color-scheme: light; font-family: serif; font-size: 11pt; print-color-adjust: exact; -webkit-print-color-adjust: exact; }}
body {{ background: #fffdf6; }}
h1 {{ break-after: avoid; }}
.break {{ break-before: page; }}
.keep {{ break-inside: avoid; border: 1px solid #333; padding: 8px; background: #e8f0ff; }}
table {{ border-collapse: collapse; width: 100%; }}
thead {{ display: table-header-group; }}
tr {{ break-inside: avoid; }}
td, th {{ border: 1px solid #999; padding: 3px 6px; }}
</style>
</head>
<body>
<h1 id="top">Lisbon trip</h1>
<p>{filler}</p>
<p><a href="{LINK}">An external link</a> and <a href="#end">an anchor to the end</a>.</p>
<svg width="200" height="60" viewBox="0 0 200 60" role="img" aria-label="A bar"><rect x="0" y="10" width="140" height="40" fill="#2a6f4e"/></svg>
<h2 class="break">Packing</h2>
<div class="keep"><p>This block must stay on one page. {filler}</p></div>
<h2 class="break">Table</h2>
<table><thead><tr><th>Name</th><th>Place</th><th>Count</th></tr></thead><tbody>
{rows}</tbody></table>
<h2 class="break" id="end">Afterword</h2>
<p>{filler}</p>
</body>
</html>"##
    )
}
