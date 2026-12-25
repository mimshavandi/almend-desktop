//! A fetched page as an outline the model can read in two steps: a short map of the page,
//! then one section of it (#369).
//!
//! A whole article would fill a small model's context, so a long page comes back as its
//! title, its headings with their sizes and the start of its text, and the model asks for
//! one section by number or by words in its heading. A short page comes back whole.
//!
//! HTML is turned into markdown by `htmd` (Apache-2.0), with nesting capped and page chrome
//! (scripts, styles, navigation, footers) skipped, then split at its headings.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A page whose text is at most this many characters comes back whole.
pub const WHOLE_PAGE_CHARS: usize = 6_000;
/// The most characters of one section returned at a time.
pub const SECTION_CHARS: usize = 12_000;
/// The characters of the page's start shown in the map.
const MAP_START_CHARS: usize = 1_200;
/// The most headings listed in the map.
const MAP_HEADINGS: usize = 60;
/// How long a fetched page is kept.
pub const CACHE_TTL: Duration = Duration::from_secs(60 * 60);
/// The most pages kept.
const CACHE_PAGES: usize = 16;

/// A piece of the page under one heading (the first one may have none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// 1 to 6, or 0 for the text before the first heading.
    pub level: u8,
    pub heading: String,
    pub text: String,
}

/// A page, split at its headings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    /// Where the page came from after redirects; set by whoever fetched it.
    pub address: String,
    pub sections: Vec<Section>,
}

/// Tags whose content is not the page's text.
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "head", "nav", "footer", "aside", "iframe",
    "select", "button", "canvas", "object", "embed",
];
/// Elements nested deeper than this are left out (a page built to blow up a converter).
const MAX_NESTING: usize = 64;
/// The longest title or heading kept, in characters.
const MAX_HEADING_CHARS: usize = 200;

impl Page {
    /// Reads HTML.
    pub fn from_html(html: &str) -> Page {
        let converter = htmd::HtmlToMarkdown::builder()
            .options(htmd::options::Options {
                nesting_depth_limit: htmd::options::NestingDepthLimit::Omit(MAX_NESTING),
                ..Default::default()
            })
            .skip_tags(SKIPPED.to_vec())
            .build();
        // A page htmd can't read is an empty page, not a crash.
        let markdown = converter.convert(html).unwrap_or_default();
        let mut page = Page::from_text(&markdown);
        page.title = title_of(html);
        page
    }

    /// Reads plain text or markdown: a line starting with `#` is a heading (not inside a
    /// fenced block).
    pub fn from_text(text: &str) -> Page {
        let mut sections: Vec<Section> = Vec::new();
        let mut cur = Section {
            level: 0,
            heading: String::new(),
            text: String::new(),
        };
        // The fence that is open: its character and length.
        let mut fence: Option<(char, usize)> = None;
        let finish = |s: Section, into: &mut Vec<Section>| {
            let text = s.text.trim().to_owned();
            if !text.is_empty() || !s.heading.is_empty() {
                into.push(Section { text, ..s });
            }
        };
        for line in text.lines() {
            let t = line.trim_start();
            if let Some(c) = t.chars().next().filter(|c| matches!(c, '`' | '~')) {
                let run = t.chars().take_while(|x| *x == c).count();
                if run >= 3 {
                    match fence {
                        // A backtick fence's info string has no backtick (```x``` is code
                        // in a line, not a fence).
                        None if c == '`' && t[run..].contains('`') => {}
                        None => fence = Some((c, run)),
                        // Closes only on the same character, as long, with nothing after it.
                        Some((fc, n)) if fc == c && run >= n && t[run..].trim().is_empty() => {
                            fence = None;
                        }
                        Some(_) => {}
                    }
                }
            }
            let fenced = fence.is_some();
            // Four spaces of indent make code, not a heading.
            let indent = line.len() - t.len();
            let hashes = t.chars().take_while(|c| *c == '#').count();
            if !fenced
                && indent <= 3
                && !line.starts_with('\t')
                && (1..=6).contains(&hashes)
                && t[hashes..].starts_with(' ')
            {
                let done = std::mem::replace(
                    &mut cur,
                    Section {
                        level: u8::try_from(hashes).unwrap_or(6),
                        heading: t[hashes..]
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .chars()
                            .take(MAX_HEADING_CHARS)
                            .collect(),
                        text: String::new(),
                    },
                );
                finish(done, &mut sections);
            } else {
                cur.text.push_str(line);
                cur.text.push('\n');
            }
        }
        finish(cur, &mut sections);
        Page {
            title: String::new(),
            address: String::new(),
            sections,
        }
    }

    /// The same page, marked with where it came from.
    pub fn with_address(mut self, address: String) -> Page {
        self.address = address;
        self
    }

    /// The characters of text in the whole page.
    pub fn chars(&self) -> usize {
        self.sections
            .iter()
            .map(|s| s.heading.chars().count() + s.text.chars().count())
            .sum()
    }

    /// The page as the model first sees it: whole when short, else the map.
    pub fn first_view(&self) -> String {
        if self.chars() <= WHOLE_PAGE_CHARS {
            return self.whole();
        }
        self.map()
    }

    fn whole(&self) -> String {
        let mut s = String::new();
        if !self.title.is_empty() {
            s.push_str(&format!("# {}\n\n", self.title));
        }
        for sec in &self.sections {
            if sec.level > 0 {
                s.push_str(&format!(
                    "{} {}\n",
                    "#".repeat(usize::from(sec.level)),
                    sec.heading
                ));
            }
            s.push_str(&sec.text);
            s.push_str("\n\n");
        }
        s.trim_end().to_owned()
    }

    /// Title, size, the headings with their sizes, and the start of the text.
    pub fn map(&self) -> String {
        let mut s = format!(
            "{}The page is long ({} characters). Its sections:\n",
            if self.title.is_empty() {
                String::new()
            } else {
                format!("# {}\n\n", self.title)
            },
            self.chars()
        );
        for (i, sec) in self.sections.iter().enumerate().take(MAP_HEADINGS) {
            let name = if sec.heading.is_empty() {
                "(start of the page)"
            } else {
                &sec.heading
            };
            s.push_str(&format!(
                "{}. {}{} ({} characters)\n",
                i + 1,
                "  ".repeat(usize::from(sec.level.saturating_sub(1))),
                name,
                sec.text.chars().count()
            ));
        }
        if self.sections.len() > MAP_HEADINGS {
            s.push_str(&format!(
                "…and {} more sections.\n",
                self.sections.len() - MAP_HEADINGS
            ));
        }
        let start: String = self
            .sections
            .iter()
            .map(|x| x.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n")
            .chars()
            .take(MAP_START_CHARS)
            .collect();
        s.push_str(&format!("\nThe start of the text:\n{start}…\n"));
        s.push_str("\nTo read one section, call again with `section` set to its number or to words from its heading.");
        s
    }

    /// One section, found by its number or by words in its heading. A section over
    /// [`SECTION_CHARS`] comes in parts of that size; `part` counts from 1.
    pub fn section(&self, which: &str, part: usize) -> Result<String, String> {
        let which = which.trim();
        if which.is_empty() {
            return Err("`section` is empty. Call again without it to see the list.".into());
        }
        // A number is a position; when there is no such section it may be words of a heading
        // ("2024", "10 things").
        let by_number = which
            .trim_end_matches('.')
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| self.sections.get(i));
        let w = which.to_lowercase();
        let found = by_number.or_else(|| {
            self.sections
                .iter()
                .find(|s| s.heading.to_lowercase().contains(&w))
        });
        let Some(sec) = found else {
            return Err(format!(
                "No section matches `{which}`. Call again without `section` to see the list."
            ));
        };
        let total = sec.text.chars().count();
        let parts = total.div_ceil(SECTION_CHARS).max(1);
        if part == 0 || part > parts {
            return Err(format!(
                "The section has {parts} part(s); `part` must be from 1 to {parts}."
            ));
        }
        let text: String = sec
            .text
            .chars()
            .skip((part - 1) * SECTION_CHARS)
            .take(SECTION_CHARS)
            .collect();
        Ok(format!(
            "{}{}{}",
            if sec.heading.is_empty() {
                String::new()
            } else {
                format!("## {}\n\n", sec.heading)
            },
            text,
            if parts > 1 {
                if part < parts {
                    format!(
                        "\n\n[Part {part} of {parts}. Call again with `part`: {} for the next.]",
                        part + 1
                    )
                } else {
                    format!("\n\n[Part {part} of {parts}, the last.]")
                }
            } else {
                String::new()
            }
        ))
    }
}

/// The text of the page's `<title>`, without tags, at most [`MAX_HEADING_CHARS`] long. Looked
/// for in the first 64 KB only, where a page keeps its head.
fn title_of(html: &str) -> String {
    let head: String = html.chars().take(64 * 1024).collect();
    let lower = head.to_ascii_lowercase();
    let Some(open) = lower.find("<title") else {
        return String::new();
    };
    let Some(start) = lower[open..].find('>').map(|i| open + i + 1) else {
        return String::new();
    };
    let end = lower[start..]
        .find("</title")
        .map_or(head.len(), |i| start + i);
    let raw: String = head[start..end].chars().take(2_000).collect();
    let text = htmd::convert(format!("<p>{}</p>", raw.replace('<', "&lt;"))).unwrap_or_default();
    // htmd escapes markdown characters (`\&`); a title is plain text.
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek().is_some_and(char::is_ascii_punctuation) {
            continue;
        }
        plain.push(c);
    }
    plain
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_HEADING_CHARS)
        .collect()
}

/// The cache key of an address: without its `#fragment` (the site never sees it) and a
/// trailing slash.
fn key(url: &str) -> &str {
    url.split('#')
        .next()
        .unwrap_or(url)
        .trim()
        .trim_end_matches('/')
}

/// Pages fetched in the last hour, so a second look at a section doesn't ask the site again.
#[derive(Default)]
pub struct PageCache {
    pages: Mutex<HashMap<String, (Instant, Arc<Page>)>>,
}

impl PageCache {
    pub fn get(&self, url: &str) -> Option<Arc<Page>> {
        self.get_at(url, Instant::now())
    }

    /// Keeps `page` and returns it as it is kept.
    pub fn put(&self, url: &str, page: Page) -> Arc<Page> {
        self.put_at(url, page, Instant::now())
    }

    fn get_at(&self, url: &str, now: Instant) -> Option<Arc<Page>> {
        let url = key(url);
        let mut pages = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        match pages.get(url) {
            Some((at, page)) if now.saturating_duration_since(*at) < CACHE_TTL => {
                Some(Arc::clone(page))
            }
            Some(_) => {
                pages.remove(url);
                None
            }
            None => None,
        }
    }

    fn put_at(&self, url: &str, page: Page, now: Instant) -> Arc<Page> {
        let url = key(url);
        let mut pages = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        pages.retain(|_, (at, _)| now.saturating_duration_since(*at) < CACHE_TTL);
        if pages.len() >= CACHE_PAGES
            && let Some(oldest) = pages
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone())
        {
            pages.remove(&oldest);
        }
        let page = Arc::new(page);
        pages.insert(url.to_owned(), (now, Arc::clone(&page)));
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: &str = "<html><head><title>Rent &amp; you</title><style>p{}</style></head>\
        <body><nav>Home | About</nav><h1>Rent</h1><p>Intro text.</p>\
        <script>alert(1)</script><h2>Increases</h2><p>A <b>landlord</b> may raise rent.</p>\
        <h2>Notices</h2><p>Give 60&nbsp;days &#39;notice&#39;.</p><!-- hidden --><footer>© me</footer>\
        </body></html>";

    #[test]
    fn html_becomes_titled_sections_without_scripts_styles_or_page_chrome() {
        let p = Page::from_html(HTML);
        assert_eq!(p.title, "Rent & you");
        let names: Vec<_> = p.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(names, ["Rent", "Increases", "Notices"]);
        assert_eq!(p.sections[0].text, "Intro text.");
        assert!(
            p.sections[1].text.contains("landlord"),
            "{:?}",
            p.sections[1]
        );
        assert!(p.sections[2].text.contains("60"), "{:?}", p.sections[2]);
        let all = p.whole();
        for gone in ["alert", "Home | About", "hidden", "©", "p{}"] {
            assert!(!all.contains(gone), "{gone}: {all}");
        }
    }

    #[test]
    fn a_short_page_comes_back_whole_and_a_long_one_as_a_map_then_a_section() {
        let short = Page::from_html(HTML);
        assert!(short.first_view().contains("60"));
        let long_text = "word ".repeat(2_000);
        let html = format!(
            "<h1>Guide</h1><p>{long_text}</p><h2>Setup</h2><p>Install it.</p><h2>Usage</h2><p>Run it.</p>"
        );
        let p = Page::from_html(&html);
        let map = p.first_view();
        assert!(map.contains("The page is long"), "{map}");
        assert!(
            map.contains("Setup (11 characters)") || map.contains("Setup"),
            "{map}"
        );
        assert!(map.chars().count() < 2_500, "{}", map.chars().count());
        assert_eq!(p.section("3", 1).unwrap(), "## Usage\n\nRun it.");
        assert_eq!(p.section("setup", 1).unwrap(), "## Setup\n\nInstall it.");
        assert!(
            p.section("nothing here", 1)
                .unwrap_err()
                .contains("No section")
        );
        assert!(p.section("99", 1).is_err());
        assert!(p.section("0", 1).is_err());
    }

    #[test]
    fn a_number_that_is_no_section_is_words_and_an_empty_one_is_refused() {
        let p = Page::from_text("# 10 Things\none\n# 2024 plans\ntwo");
        assert!(p.section("10", 1).unwrap().contains("one"));
        assert!(p.section("2024", 1).unwrap().contains("two"));
        assert!(
            p.section("2", 1).unwrap().contains("two"),
            "a position first"
        );
        assert!(p.section(" . ", 1).is_err());
        assert!(p.section("", 1).is_err());
    }

    #[test]
    fn a_fence_closes_only_on_its_own_marker_and_a_one_line_fence_opens_nothing() {
        let p = Page::from_text("# A\n```x``` text\n# B\n~~~\n```\n# inside\n~~~\n# C");
        let names: Vec<_> = p.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"], "{names:?}");
    }

    #[test]
    fn a_section_over_the_limit_says_so() {
        let html = format!("<h1>Big</h1><p>{}</p>", "x".repeat(SECTION_CHARS + 50));
        let s = Page::from_html(&html).section("1", 1).unwrap();
        assert!(s.contains("[Part 1 of 2."), "{s}");
        assert!(s.chars().count() < SECTION_CHARS + 100);
        let p = Page::from_html(&html);
        let second = p.section("1", 2).unwrap();
        assert!(second.ends_with("[Part 2 of 2, the last.]"), "{second}");
        assert!(p.section("1", 3).is_err() && p.section("1", 0).is_err());
        // A page with no heading is one section, and all of it can be read.
        let flat = Page::from_text(&"y".repeat(SECTION_CHARS * 2 + 5));
        assert_eq!(
            flat.section("1", 3)
                .unwrap()
                .chars()
                .take(5)
                .collect::<String>(),
            "yyyyy"
        );
    }

    #[test]
    fn four_spaces_of_indent_is_code_not_a_heading_and_the_cache_key_ignores_slash_and_fragment() {
        let p = Page::from_text("# A\n    # not\n   # yes\n\t# not either");
        let names: Vec<_> = p.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(names, ["A", "yes"], "{names:?}");
        let c = PageCache::default();
        c.put("https://a.example/x/", Page::from_text("hi"));
        assert!(c.get("https://a.example/x#top").is_some());
        assert!(c.get("https://a.example/x/#top").is_some());
        assert!(c.get("https://a.example/y").is_none());
    }

    #[test]
    fn markdown_headings_split_text_but_a_hash_in_a_code_block_does_not() {
        let p =
            Page::from_text("intro\n# One\nbody one\n```\n# not a heading\n```\n## Two\nbody two");
        let names: Vec<_> = p.sections.iter().map(|s| s.heading.as_str()).collect();
        assert_eq!(names, ["", "One", "Two"]);
        assert!(p.sections[1].text.contains("# not a heading"));
    }

    /// Runs `f` and fails if it took longer than `secs` (a debug build, so generous).
    fn within<T>(secs: u64, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let out = f();
        assert!(
            start.elapsed() < Duration::from_secs(secs),
            "took {:?}",
            start.elapsed()
        );
        out
    }

    #[test]
    fn pages_built_to_break_a_converter_are_read_in_bounded_time_and_size() {
        // Ten thousand nested elements.
        let deep = format!("{}text{}", "<div>".repeat(10_000), "</div>".repeat(10_000));
        let p = within(20, || Page::from_html(&deep));
        assert!(p.chars() < 100_000);
        // Five megabytes of ampersands with no semicolon.
        let amps = format!("<p>{}</p>", "&".repeat(5 * 1024 * 1024));
        let p = within(20, || Page::from_html(&amps));
        assert!(p.first_view().chars().count() < 20_000);
        // Unclosed tags of every kind that used to swallow the page.
        for bad in [
            "<title>never closed <h1>x</h1><p>body</p>",
            "<h1>never closed <p>body</p>",
            "<form><h1>Hi</h1><p>text</p></form>",
            "<nav><nav></nav>text",
            "<script>x",
            "<",
            "<<>>",
            "<p",
            "&#xZZ; &#99999999; &",
        ] {
            let p = within(5, || Page::from_html(bad));
            assert!(p.title.chars().count() <= MAX_HEADING_CHARS, "{bad}");
            assert!(
                p.sections
                    .iter()
                    .all(|s| s.heading.chars().count() <= MAX_HEADING_CHARS)
            );
        }
        // A huge page of many headings and paragraphs, under the fetcher's 5 MB cap.
        let big: String = (0..40_000)
            .map(|i| format!("<h2>Part {i}</h2><p>some text for part {i}</p>"))
            .collect();
        let p = within(30, || Page::from_html(&big));
        assert!(
            p.first_view().chars().count() < 6_000,
            "{}",
            p.first_view().len()
        );
        // A title with no end and a heading that is a megabyte long are cut.
        let long = format!("<title>{}", "t".repeat(1_000_000));
        assert!(Page::from_html(&long).title.chars().count() <= MAX_HEADING_CHARS);
        let long = format!("<h1>{}</h1><p>x</p>", "h".repeat(1_000_000));
        assert!(Page::from_html(&long).first_view().chars().count() < 6_000);
    }

    #[test]
    fn the_cache_keeps_a_page_for_an_hour_and_no_more_than_its_limit() {
        let c = PageCache::default();
        let t0 = Instant::now();
        let p = Page::from_text("hello");
        c.put_at("https://a.example/#top", p.clone(), t0);
        assert_eq!(
            c.get_at("https://a.example/", t0 + Duration::from_secs(3_599)),
            Some(Arc::new(p))
        );
        assert_eq!(c.get_at("https://a.example/", t0 + CACHE_TTL), None);
        assert_eq!(
            c.get_at("https://a.example/", t0),
            None,
            "dropped once expired"
        );
        for i in 0..CACHE_PAGES + 5 {
            c.put_at(
                &format!("https://x.example/{i}"),
                Page::from_text("x"),
                t0 + Duration::from_secs(i as u64),
            );
        }
        assert!(c.pages.lock().unwrap().len() <= CACHE_PAGES);
        assert!(
            c.get_at("https://x.example/0", t0 + Duration::from_secs(60))
                .is_none()
        );
    }
}
