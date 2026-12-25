//! A fetched page as an outline the model can read in two steps: a short map of the page,
//! then one section of it (#369).
//!
//! A whole article would fill a small model's context, so a long page comes back as its
//! title, its headings with their sizes and the start of its text, and the model asks for
//! one section by number or by words in its heading. A short page comes back whole.
//!
//! TODO(#369): this is a minimal internal HTML reader (tags stripped, script, style and
//! page chrome dropped, headings split the text). A real HTML-to-markdown crate would keep
//! lists, links and tables; replace [`Page::from_html`] when one is approved.

use std::collections::HashMap;
use std::sync::Mutex;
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
const CACHE_PAGES: usize = 32;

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
    pub sections: Vec<Section>,
}

/// Tags whose content is not the page's text.
const SKIPPED: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "head", "nav", "footer", "aside", "form",
    "iframe", "select", "button",
];
/// Tags that end a line of text.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "br",
    "li",
    "tr",
    "section",
    "article",
    "main",
    "ul",
    "ol",
    "table",
    "pre",
    "blockquote",
    "dd",
    "dt",
    "hr",
    "figure",
    "figcaption",
    "details",
    "summary",
];

impl Page {
    /// Reads HTML.
    pub fn from_html(html: &str) -> Page {
        let mut title = String::new();
        let mut out = Builder::default();
        let mut skip: Option<String> = None;
        let mut in_title = false;
        let mut rest = html;
        while !rest.is_empty() {
            let Some(lt) = rest.find('<') else {
                if skip.is_none() {
                    push_text(&mut out, &mut title, in_title, rest);
                }
                break;
            };
            if skip.is_none() {
                push_text(&mut out, &mut title, in_title, &rest[..lt]);
            }
            rest = &rest[lt..];
            if let Some(after) = rest.strip_prefix("<!--") {
                rest = after.find("-->").map_or("", |e| &after[e + 3..]);
                continue;
            }
            let Some(gt) = rest.find('>') else { break };
            let tag = &rest[1..gt];
            rest = &rest[gt + 1..];
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect::<String>()
                .to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            if let Some(s) = &skip {
                if closing && *s == name {
                    skip = None;
                }
                continue;
            }
            if name == "title" {
                in_title = !closing;
                continue;
            }
            if !closing && !tag.ends_with('/') && SKIPPED.contains(&name.as_str()) && name != "head"
            {
                skip = Some(name);
                continue;
            }
            if name == "head" {
                continue;
            }
            let level = match name.as_bytes() {
                [b'h', d @ b'1'..=b'6'] => Some(d - b'0'),
                _ => None,
            };
            if let Some(l) = level {
                if closing {
                    out.end_heading();
                } else {
                    out.start_heading(l);
                }
            } else if BLOCKS.contains(&name.as_str()) {
                out.line_break();
            }
        }
        Page {
            title: collapse(&title),
            sections: out.finish(),
        }
    }

    /// Reads plain text or markdown: a line starting with `#` is a heading.
    pub fn from_text(text: &str) -> Page {
        let mut out = Builder::default();
        for line in text.lines() {
            let t = line.trim_start();
            let hashes = t.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes) && t[hashes..].starts_with(' ') {
                out.start_heading(u8::try_from(hashes).unwrap_or(6));
                out.text(t[hashes..].trim());
                out.end_heading();
            } else {
                out.text(line);
                out.line_break();
            }
        }
        Page {
            title: String::new(),
            sections: out.finish(),
        }
    }

    /// The characters of text in the whole page.
    pub fn chars(&self) -> usize {
        self.sections.iter().map(|s| s.text.chars().count()).sum()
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

    /// One section, found by its number or by words in its heading.
    pub fn section(&self, which: &str) -> Result<String, String> {
        let which = which.trim();
        let found = match which.trim_end_matches('.').parse::<usize>() {
            Ok(n) => n.checked_sub(1).and_then(|i| self.sections.get(i)),
            Err(_) => {
                let w = which.to_lowercase();
                self.sections
                    .iter()
                    .find(|s| s.heading.to_lowercase().contains(&w))
            }
        };
        let Some(sec) = found else {
            return Err(format!(
                "No section matches `{which}`. Call again without `section` to see the list."
            ));
        };
        let text: String = sec.text.chars().take(SECTION_CHARS).collect();
        let cut = sec.text.chars().count() > SECTION_CHARS;
        Ok(format!(
            "{}{}{}",
            if sec.heading.is_empty() {
                String::new()
            } else {
                format!("## {}\n\n", sec.heading)
            },
            text,
            if cut {
                "\n\n[The section is longer; this is its first part.]"
            } else {
                ""
            }
        ))
    }
}

#[derive(Default)]
struct Builder {
    sections: Vec<Section>,
    current: String,
    heading: Option<(u8, String)>,
    open_level: u8,
    open_heading: String,
}

impl Builder {
    fn flush(&mut self) {
        let text = collapse_lines(&std::mem::take(&mut self.current));
        if !text.is_empty() || !self.open_heading.is_empty() {
            self.sections.push(Section {
                level: self.open_level,
                heading: std::mem::take(&mut self.open_heading),
                text,
            });
        }
    }

    fn start_heading(&mut self, level: u8) {
        self.flush();
        self.heading = Some((level, String::new()));
    }

    fn end_heading(&mut self) {
        if let Some((level, text)) = self.heading.take() {
            self.open_level = level;
            self.open_heading = collapse(&text);
        }
    }

    fn text(&mut self, t: &str) {
        match &mut self.heading {
            Some((_, h)) => h.push_str(t),
            None => self.current.push_str(t),
        }
    }

    fn line_break(&mut self) {
        if self.heading.is_none() {
            self.current.push('\n');
        }
    }

    fn finish(mut self) -> Vec<Section> {
        self.end_heading();
        self.flush();
        self.sections
    }
}

fn push_text(out: &mut Builder, title: &mut String, in_title: bool, t: &str) {
    let t = decode_entities(t);
    if in_title {
        title.push_str(&t);
    } else {
        out.text(&t);
    }
}

/// Runs of spaces and tabs become one space; the text is trimmed.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Each line collapsed, blank lines dropped.
fn collapse_lines(s: &str) -> String {
    s.lines()
        .map(collapse)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let Some(semi) = rest.find(';').filter(|e| *e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => ent
                .strip_prefix('#')
                .and_then(|n| {
                    n.strip_prefix(['x', 'X'])
                        .map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())
                })
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Pages fetched in the last hour, so a second look at a section doesn't ask the site again.
#[derive(Default)]
pub struct PageCache {
    pages: Mutex<HashMap<String, (Instant, Page)>>,
}

impl PageCache {
    pub fn get(&self, url: &str) -> Option<Page> {
        self.get_at(url, Instant::now())
    }

    pub fn put(&self, url: &str, page: Page) {
        self.put_at(url, page, Instant::now());
    }

    fn get_at(&self, url: &str, now: Instant) -> Option<Page> {
        let mut pages = self.pages.lock().unwrap_or_else(|p| p.into_inner());
        match pages.get(url) {
            Some((at, page)) if now.saturating_duration_since(*at) < CACHE_TTL => {
                Some(page.clone())
            }
            Some(_) => {
                pages.remove(url);
                None
            }
            None => None,
        }
    }

    fn put_at(&self, url: &str, page: Page, now: Instant) {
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
        pages.insert(url.to_owned(), (now, page));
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
        assert_eq!(p.sections[1].text, "A landlord may raise rent.");
        assert_eq!(p.sections[2].text, "Give 60 days 'notice'.");
        let all = p.whole();
        for gone in ["alert", "Home | About", "hidden", "©", "p{}"] {
            assert!(!all.contains(gone), "{gone}");
        }
    }

    #[test]
    fn a_short_page_comes_back_whole_and_a_long_one_as_a_map_then_a_section() {
        let short = Page::from_html(HTML);
        assert!(short.first_view().contains("Give 60 days"));
        let long_text = "word ".repeat(2_000);
        let html = format!(
            "<h1>Guide</h1><p>{long_text}</p><h2>Setup</h2><p>Install it.</p><h2>Usage</h2><p>Run it.</p>"
        );
        let p = Page::from_html(&html);
        let map = p.first_view();
        assert!(map.contains("The page is long"), "{map}");
        assert!(
            map.contains("2. Setup (11 characters)") || map.contains("2.   Setup"),
            "{map}"
        );
        assert!(map.chars().count() < 2_500, "{}", map.chars().count());
        assert_eq!(p.section("3").unwrap(), "## Usage\n\nRun it.");
        assert_eq!(p.section("setup").unwrap(), "## Setup\n\nInstall it.");
        assert!(
            p.section("nothing here")
                .unwrap_err()
                .contains("No section")
        );
        assert!(p.section("99").is_err());
        assert!(p.section("0").is_err());
    }

    #[test]
    fn a_section_over_the_limit_says_so() {
        let html = format!("<h1>Big</h1><p>{}</p>", "x".repeat(SECTION_CHARS + 50));
        let s = Page::from_html(&html).section("1").unwrap();
        assert!(s.ends_with("this is its first part.]"));
        assert!(s.chars().count() < SECTION_CHARS + 100);
    }

    #[test]
    fn markdown_headings_split_plain_text_and_odd_html_does_not_panic() {
        let p = Page::from_text("intro\n# One\nbody one\n## Two\nbody two");
        assert_eq!(p.sections.len(), 3);
        assert_eq!(p.sections[2].heading, "Two");
        for bad in [
            "<",
            "<<>>",
            "<h1>unclosed",
            "&#xZZ; &#99999999; &",
            "<p",
            "</>",
            "<script>x",
        ] {
            let _ = Page::from_html(bad);
        }
    }

    #[test]
    fn the_cache_keeps_a_page_for_an_hour_and_no_more_than_its_limit() {
        let c = PageCache::default();
        let t0 = Instant::now();
        let p = Page::from_text("hello");
        c.put_at("https://a.example/", p.clone(), t0);
        assert_eq!(
            c.get_at("https://a.example/", t0 + Duration::from_secs(3_599)),
            Some(p)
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
