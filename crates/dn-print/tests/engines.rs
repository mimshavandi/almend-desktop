//! The verification spike (ADR-0024 A.4): the fixed document printed by this operating
//! system's own engine, and the file checked. The target has its own `main` because the
//! engines want the main thread. A failed check exits non-zero, so the `rust` job on each
//! operating system is the spike's result for that system.
//!
//! Checks that decide whether the engine path stands are asserted. What the ADR only asks us
//! to find out (tagging, language, repeated table headers, link targets inside the file) is
//! printed as `finding:` lines, which the PR body copies.

use dn_print::{Page, spike};
use lopdf::{Document, Object, ObjectId};
use std::time::Instant;

fn text(doc: &Document, page: u32) -> String {
    doc.extract_text(&[page]).unwrap_or_default()
}

fn name_of(doc: &Document, o: &Object) -> Option<String> {
    let o = match o {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        o => o,
    };
    o.as_name()
        .ok()
        .map(|n| String::from_utf8_lossy(n).into_owned())
}

fn resolve<'a>(doc: &'a Document, o: &'a Object) -> Option<&'a Object> {
    match o {
        Object::Reference(id) => doc.get_object(*id).ok(),
        o => Some(o),
    }
}

fn media_box(doc: &Document, page: ObjectId) -> [f32; 4] {
    // MediaBox may be inherited from the page tree.
    let mut id = page;
    for _ in 0..8 {
        let d = doc.get_dictionary(id).expect("page dictionary");
        if let Ok(b) = d.get(b"MediaBox").map(|o| resolve(doc, o).unwrap()) {
            let a = b.as_array().expect("MediaBox array");
            let n: Vec<f32> = a.iter().map(|x| x.as_float().unwrap_or(0.0)).collect();
            return [n[0], n[1], n[2], n[3]];
        }
        id = d
            .get(b"Parent")
            .and_then(|p| p.as_reference())
            .expect("MediaBox or Parent");
    }
    panic!("no MediaBox");
}

/// Every font on every page has an embedded font file.
fn unembedded_fonts(doc: &Document) -> Vec<String> {
    let mut bad = vec![];
    for (_, page) in doc.get_pages() {
        let Ok(fonts) = doc.get_page_fonts(page) else {
            continue;
        };
        for (name, font) in fonts {
            // A Type0 font's descriptor is on its descendant.
            let desc_owner = match font
                .get(b"DescendantFonts")
                .ok()
                .and_then(|d| resolve(doc, d))
                .and_then(|d| d.as_array().ok())
                .and_then(|a| a.first())
                .and_then(|d| resolve(doc, d))
                .and_then(|d| d.as_dict().ok())
            {
                Some(d) => d,
                None => font,
            };
            let embedded = desc_owner
                .get(b"FontDescriptor")
                .ok()
                .and_then(|d| resolve(doc, d))
                .and_then(|d| d.as_dict().ok())
                .is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"));
            if !embedded {
                bad.push(String::from_utf8_lossy(&name).into_owned());
            }
        }
    }
    bad
}

/// The target of every link annotation: a URI, or "internal" for a destination.
fn links(doc: &Document) -> Vec<String> {
    let mut out = vec![];
    for (_, page) in doc.get_pages() {
        let Ok(annots) = doc.get_page_annotations(page) else {
            continue;
        };
        for a in annots {
            if name_of(doc, a.get(b"Subtype").unwrap()).as_deref() != Some("Link") {
                continue;
            }
            let uri = a
                .get(b"A")
                .ok()
                .and_then(|x| resolve(doc, x))
                .and_then(|x| x.as_dict().ok())
                .and_then(|d| d.get(b"URI").ok())
                .and_then(|u| resolve(doc, u))
                .and_then(|u| u.as_str().ok())
                .map(|u| String::from_utf8_lossy(u).into_owned());
            out.push(uri.unwrap_or_else(|| "internal".into()));
        }
    }
    out
}

/// One line per check, `ok` or `FAIL`; the process exits non-zero if any failed.
#[derive(Default)]
struct Checks {
    failed: u32,
}

impl Checks {
    fn check(&mut self, name: &str, pass: bool, detail: impl std::fmt::Display) {
        println!(
            "check: {} {name} ({detail})",
            if pass { "ok  " } else { "FAIL" }
        );
        self.failed += u32::from(!pass);
    }
}

fn main() {
    let mut c = Checks::default();
    let out = std::env::temp_dir().join("dn-print-spike.pdf");
    let _ = std::fs::remove_file(&out);
    let started = Instant::now();
    let printed = dn_print::print_html_to_pdf(&spike::html(), Page::A4, &out);
    let took = started.elapsed();
    c.check("the engine prints", printed.is_ok(), format!("{printed:?}"));
    let doc = printed.ok().and_then(|()| Document::load(&out).ok());
    c.check("the file is a PDF", doc.is_some(), out.display());
    let Some(doc) = doc else {
        println!("check: the rest can't run without a file");
        std::process::exit(1);
    };
    let pages = doc.get_pages();
    let n = pages.len() as u32;

    c.check(
        "prints in under 30 s",
        took.as_secs() < 30,
        format!("{took:?}"),
    );
    c.check("4 to 7 pages", (4..=7).contains(&n), format!("{n} pages"));
    let not_a4: Vec<_> = pages
        .iter()
        .map(|(no, id)| (no, media_box(&doc, *id)))
        .filter(|(_, b)| (b[2] - b[0] - 595.28).abs() >= 2.0 || (b[3] - b[1] - 841.89).abs() >= 2.0)
        .collect();
    c.check("every page is A4", not_a4.is_empty(), format!("{not_a4:?}"));
    let unembedded = unembedded_fonts(&doc);
    c.check(
        "every font is embedded",
        unembedded.is_empty(),
        format!("{unembedded:?}"),
    );
    let page_of = |needle: &str| (1..=n).find(|p| text(&doc, *p).contains(needle));
    for w in spike::WORDS {
        c.check(
            &format!("{w:?} extracts as text"),
            page_of(w).is_some(),
            format!("page {:?}", page_of(w)),
        );
    }
    c.check(
        "the title is on page 1",
        page_of("Lisbon") == Some(1),
        format!("{:?}", page_of("Lisbon")),
    );
    c.check(
        "break-before: page, each section on its own page",
        page_of("Packing") == Some(2)
            && page_of("Table") == Some(3)
            && page_of("Afterword") == Some(n),
        format!(
            "Packing {:?}, Table {:?}, Afterword {:?} of {n}",
            page_of("Packing"),
            page_of("Table"),
            page_of("Afterword")
        ),
    );
    c.check(
        "the long table splits across pages",
        page_of("Row 60") > page_of("Row 1"),
        format!(
            "Row 1 on {:?}, Row 60 on {:?}",
            page_of("Row 1"),
            page_of("Row 60")
        ),
    );
    c.check(
        "break-inside: avoid keeps the block with its heading",
        page_of("This block must stay") == page_of("Packing"),
        format!("{:?}", page_of("This block must stay")),
    );
    let info = doc
        .trailer
        .get(b"Info")
        .ok()
        .and_then(|i| resolve(&doc, i))
        .and_then(|i| i.as_dict().ok());
    let title = info
        .and_then(|i| i.get(b"Title").ok())
        .and_then(|t| t.as_str().ok())
        .map(|t| String::from_utf8_lossy(t).into_owned());
    c.check(
        "the title is in the PDF's metadata",
        title.as_deref() == Some(spike::TITLE),
        format!("{title:?}"),
    );
    let found = links(&doc);
    c.check(
        "the external link is a real link annotation",
        found.iter().any(|l| l == spike::LINK),
        format!("{found:?}"),
    );

    // Letter and 16:9 (a 13.33 x 7.5 inch slide) take the page size they're given.
    for (label, page) in [
        ("Letter", Page::LETTER),
        (
            "16:9",
            Page {
                width: 13.333,
                height: 7.5,
                margin: 0.5,
            },
        ),
    ] {
        let other =
            std::env::temp_dir().join(format!("dn-print-spike-{}.pdf", label.replace(':', "x")));
        let _ = std::fs::remove_file(&other);
        let r = dn_print::print_html_to_pdf(&spike::html(), page, &other);
        let size = r
            .ok()
            .and_then(|()| Document::load(&other).ok())
            .and_then(|d| {
                let (_, first) = d.get_pages().into_iter().next()?;
                Some(media_box(&d, first))
            });
        c.check(
            &format!("{label} takes the page size it is given"),
            size.is_some_and(|b| {
                (b[2] - b[0] - page.width as f32 * 72.0).abs() < 2.0
                    && (b[3] - b[1] - page.height as f32 * 72.0).abs() < 2.0
            }),
            format!("{size:?}"),
        );
    }

    // --- findings, for the PR body ---
    let catalog = doc.catalog().expect("catalog");
    println!(
        "finding: engine produced {n} pages in {took:?}, {} bytes",
        std::fs::metadata(&out).unwrap().len()
    );
    println!("finding: tagged = {}", catalog.has(b"StructTreeRoot"));
    println!("finding: /Lang present = {}", catalog.has(b"Lang"));
    println!("finding: link annotations = {found:?}");
    let header_again = (page_of("Row 60").unwrap()..=page_of("Row 60").unwrap())
        .all(|p| p == 3 || text(&doc, p).contains("Count"));
    println!("finding: table header repeats on its later pages = {header_again}");
    println!(
        "finding: accents extract (São João) = {}",
        page_of("S\u{e3}o").is_some()
    );
    println!("checks failed: {}", c.failed);
    if c.failed > 0 {
        std::process::exit(1);
    }
}
