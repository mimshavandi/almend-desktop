//! Which short guide a turn needs, decided by rules (no model): a model that runs on this
//! computer skips `artifact_guide` (Qwen3 8B skipped it in 20 of 20 runs of the case that
//! needs it), so the app reads the one matching guide for it and puts it in the turn.
//!
//! The rules look at the person's request and at whether the chat already has an artifact.

use crate::protocol::{GUIDE_DOC, GUIDE_SLIDES};

/// What a request asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestKind {
    /// A new interactive page (React): a tool, a list, a calculator, a game.
    BuildReact,
    /// A new plain HTML page: a static page or site.
    BuildHtml,
    /// A new typed document: a report, letter, memo or article.
    BuildDoc,
    /// A new slide deck: a pitch, talk, lesson or update (ADR-0024 Amendment G, G.8).
    BuildSlides,
    /// A fix or a change to the artifact the chat already has.
    FixBug,
    /// How the artifact in the chat looks: colours, fonts, spacing, layout.
    StyleChange,
    /// A file to download (a CSV, an Excel file): `file_create` makes it (ADR-0047), so no
    /// artifact guide is loaded.
    MakeFile,
    /// Anything else: no guide is loaded.
    Other,
}

/// The guide for a design of a page.
pub const GUIDE_DESIGN: &str = "artifact-design";
/// The guide for fixing or changing an artifact.
pub const GUIDE_FIX: &str = "artifact-fix";

/// The longest a guide put in a turn may be, in characters (about 500 tokens at four
/// characters a token): the shipped guides are 1,700 to 2,000.
pub const PRELOAD_MAX_CHARS: usize = 2_100;

// A bare "deck" is left out: a card game has one. "presentation" is weighed apart, see
// `asks_for_presentation`.
const SLIDES_WORDS: &[&str] = &[
    "slide",
    "slide deck",
    "pitch deck",
    "slideshow",
    "powerpoint",
];
/// Words that name a file, not a page. Step 1 of ADR-0047 makes CSV; a request for Excel is
/// answered with the same tool (a CSV opens in a spreadsheet program), or with a plain offer.
const FILE_WORDS: &[&str] = &["csv", "xlsx", "excel", "spreadsheet file"];
/// Words that make a request about an app that uses a file, not about the file.
const APP_WORDS: &[&str] = &[
    "app",
    "tool",
    "tracker",
    "calculator",
    "dashboard",
    "game",
    "website",
    "page",
    "import",
    "upload",
    "viewer",
    "reader",
    "parse",
    "button",
];
const MAKE_VERBS: &[&str] = &[
    "make", "create", "build", "write", "design", "prepare", "draft",
];
/// The words that may follow "presentation" when it names the thing to make ("a presentation
/// for the board", "...presentation with speaker notes"), unlike "presentation layer" or
/// "presentation of the findings".
const AFTER_PRESENTATION: &[&str] = &["", "for", "about", "on", "with", "to", "that", "and"];
const DOC_WORDS: &[&str] = &[
    "report",
    "letter",
    "memo",
    "article",
    "essay",
    "proposal",
    "cover letter",
    "meeting minutes",
];
const HTML_WORDS: &[&str] = &[
    "html",
    "static page",
    "web page",
    "webpage",
    "landing page",
    "website",
    "web site",
];
const STYLE_WORDS: &[&str] = &[
    "colour",
    "color",
    "font",
    "bigger",
    "smaller",
    "larger",
    "darker",
    "lighter",
    "dark mode",
    "light mode",
    "theme",
    "style",
    "spacing",
    "padding",
    "margin",
    "rounded",
    "layout",
    "bold",
    "prettier",
    "look",
    "looks",
];
const FIX_WORDS: &[&str] = &[
    "fix",
    "bug",
    "broken",
    "doesn't work",
    "does not work",
    "doesnt work",
    "not working",
    "won't",
    "wont",
    "fixed",
    "fixes",
    "error",
    "crash",
    "wrong",
    "fails",
    "failed",
    "stuck",
    "blank",
    "nothing happens",
];
const CHANGE_WORDS: &[&str] = &[
    "change",
    "update the",
    "update it",
    "add",
    "remove",
    "delete",
    "rename",
    "replace",
    "edit",
    "move",
    "make it",
    "make the",
];
/// Changes to what the artifact does or says, not only how it looks.
const CONTENT_CHANGE_WORDS: &[&str] = &["add", "remove", "delete", "rename", "replace", "move"];
const BUILD_WORDS: &[&str] = &[
    "make",
    "build",
    "create",
    "write",
    "design",
    "app",
    "tool",
    "tracker",
    "list",
    "timer",
    "calculator",
    "converter",
    "chart",
    "quiz",
    "game",
    "dashboard",
    "form",
    "to-do",
    "todo",
    "planner",
    "generator",
    "page",
    "widget",
    "counter",
    "board",
    "table",
];

/// The text as lower-case words between single spaces, so a word is found as a word ("app"
/// is not in "apple") and a smart apostrophe reads as a plain one.
fn normalised(text: &str) -> String {
    let mut out = String::from(" ");
    let mut gap = true;
    for c in text.chars().flat_map(char::to_lowercase) {
        let c = if matches!(c, '\u{2019}' | '\u{2018}') {
            '\''
        } else {
            c
        };
        if c.is_alphanumeric() || c == '\'' || c == '-' {
            out.push(c);
            gap = false;
        } else if !gap {
            out.push(' ');
            gap = true;
        }
    }
    if !gap {
        out.push(' ');
    }
    out
}

/// Whether `text` (from [`normalised`]) has one of `words` as a word or phrase, in the
/// singular or with a plural `s`.
fn has(text: &str, words: &[&str]) -> bool {
    words
        .iter()
        .any(|w| text.contains(&format!(" {w} ")) || text.contains(&format!(" {w}s ")))
}

/// A request to make a presentation: a making verb, and "presentation" as the thing made.
fn asks_for_presentation(text: &str) -> bool {
    has(text, MAKE_VERBS)
        && ["presentation", "presentations"].iter().any(|w| {
            text.match_indices(&format!(" {w} ")).any(|(i, m)| {
                let next = text[i + m.len()..].split(' ').next().unwrap_or("");
                AFTER_PRESENTATION.contains(&next)
            })
        })
}

/// What `request` (the person's latest message) asks for. `has_artifact`: the chat already
/// has an artifact, so a fix, a change or a look change is about that one.
pub fn classify(request: &str, has_artifact: bool) -> RequestKind {
    let text = normalised(request);
    if has_artifact {
        if has(&text, FIX_WORDS) {
            return RequestKind::FixBug;
        }
        // Adding, removing or renaming something is a change to the artifact even when a
        // look word is in the same request.
        if has(&text, CONTENT_CHANGE_WORDS) {
            return RequestKind::FixBug;
        }
        if has(&text, STYLE_WORDS) {
            return RequestKind::StyleChange;
        }
        if has(&text, CHANGE_WORDS) {
            return RequestKind::FixBug;
        }
    }
    // A file to download, not a page that makes one.
    if has(&text, FILE_WORDS) && !has(&text, APP_WORDS) {
        return RequestKind::MakeFile;
    }
    // Before documents: "a presentation for the board report" is a deck.
    if (has(&text, SLIDES_WORDS) || asks_for_presentation(&text)) && !has(&text, &["html"]) {
        return RequestKind::BuildSlides;
    }
    if has(&text, DOC_WORDS) && !has(&text, &["html"]) {
        return RequestKind::BuildDoc;
    }
    if has(&text, HTML_WORDS) {
        return RequestKind::BuildHtml;
    }
    if has(&text, BUILD_WORDS) {
        return RequestKind::BuildReact;
    }
    RequestKind::Other
}

/// The guide `kind` calls for, or `None` when it calls for none.
pub fn guide_for(kind: RequestKind) -> Option<&'static str> {
    match kind {
        RequestKind::BuildReact | RequestKind::BuildHtml | RequestKind::StyleChange => {
            Some(GUIDE_DESIGN)
        }
        RequestKind::BuildDoc => Some(GUIDE_DOC),
        RequestKind::BuildSlides => Some(GUIDE_SLIDES),
        RequestKind::FixBug => Some(GUIDE_FIX),
        RequestKind::MakeFile | RequestKind::Other => None,
    }
}

/// The guide `name` as the turn carries it: said to be read already, so the model doesn't
/// call `artifact_guide` for it.
pub fn preload_text(name: &str, guide: &str) -> String {
    format!(
        "The `{name}` guide, already read for you (don't call artifact_guide for it):\n{}",
        guide.trim()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use RequestKind::*;

    #[test]
    fn a_request_for_a_file_loads_no_artifact_guide_but_an_app_that_uses_one_does() {
        let cases = [
            ("Make me a CSV of the planets.", false, MakeFile),
            (
                "Make me an Excel file of my December expenses.",
                false,
                MakeFile,
            ),
            ("I meant an Excel sheet", true, MakeFile),
            (
                "Make me a budget tracker that exports to Excel.",
                false,
                BuildReact,
            ),
            ("Add a CSV export button to it", true, FixBug),
            (
                "Build an app that imports a csv and charts it",
                false,
                BuildReact,
            ),
        ];
        for (ask, has_artifact, want) in cases {
            assert_eq!(classify(ask, has_artifact), want, "{ask}");
        }
        assert_eq!(guide_for(MakeFile), None);
    }

    #[test]
    fn requests_are_sorted_by_what_they_ask_for() {
        let cases = [
            (
                "Make me a pomodoro timer with start and reset buttons.",
                false,
                BuildReact,
            ),
            (
                "A to-do list where I can add tasks and tick them off.",
                false,
                BuildReact,
            ),
            (
                "Write a one-page formal report on our quarterly sales.",
                false,
                BuildDoc,
            ),
            ("Draft a cover letter for a nurse job.", false, BuildDoc),
            (
                "Make a ten-slide pitch deck for my robotics startup.",
                false,
                BuildSlides,
            ),
            (
                "Create a short training presentation with speaker notes.",
                false,
                BuildSlides,
            ),
            (
                "Make slides for the board, using the quarterly report.",
                false,
                BuildSlides,
            ),
            ("Make a presentation for the board.", false, BuildSlides),
            (
                "Build a presentation layer component for the settings screen.",
                false,
                BuildReact,
            ),
            (
                "Write a report with a presentation of the findings.",
                false,
                BuildDoc,
            ),
            ("How do I give a good presentation?", false, Other),
            ("Make a slide-in menu for my app.", false, BuildReact),
            (
                "Build a card game where I draw from a deck.",
                false,
                BuildReact,
            ),
            (
                "Build a simple landing page for my bakery in HTML.",
                false,
                BuildHtml,
            ),
            ("I need a website for a dog walker.", false, BuildHtml),
            ("Write the report as an html page.", false, BuildHtml),
            ("The delete button doesn't work.", true, FixBug),
            ("It shows a blank screen now.", true, FixBug),
            ("Add a button that clears the list.", true, FixBug),
            ("Rename the title to Weekly plan.", true, FixBug),
            (
                "Make the title bigger and use a darker colour.",
                true,
                StyleChange,
            ),
            ("Switch it to dark mode.", true, StyleChange),
            ("What is the capital of Portugal?", false, Other),
            ("Thanks, that is great!", true, Other),
            ("", false, Other),
        ];
        for (text, has_artifact, want) in cases {
            assert_eq!(classify(text, has_artifact), want, "{text}");
        }
    }

    #[test]
    fn words_are_matched_as_words_and_smart_quotes_read_as_plain_ones() {
        // Letters inside other words don't count.
        for text in [
            "Give me information about Portugal.",
            "Is this approach OK?",
            "Please listen to this.",
            "My reporter friend wrote a newsletter about memory.",
        ] {
            assert_eq!(classify(text, false), Other, "{text}");
        }
        assert_eq!(classify("Set a timer for 10 minutes.", false), BuildReact);
        assert_eq!(
            classify("Take the meeting minutes as a memo.", false),
            BuildDoc
        );
        for text in [
            "Any update on the lifestyle credit prefix?",
            "I also like this book, thanks.",
        ] {
            assert_eq!(classify(text, true), Other, "{text}");
        }
        // A smart apostrophe, and a plural.
        assert_eq!(
            classify("The delete button doesn\u{2019}t work.", true),
            FixBug
        );
        assert_eq!(classify("Make two apps for my team.", false), BuildReact);
        // A request that adds something and also names a look is a change.
        assert_eq!(
            classify("Make the button bigger and add a delete column.", true),
            FixBug
        );
    }

    #[test]
    fn a_fix_or_a_look_change_needs_an_artifact_to_be_about() {
        // Without an artifact in the chat the same words ask for something new.
        assert_eq!(
            classify("Fix my budget spreadsheet app.", false),
            BuildReact
        );
        assert_eq!(
            classify("A web page with a dark mode switch.", false),
            BuildHtml
        );
        assert_eq!(classify("Change the font", true), StyleChange);
    }

    #[test]
    fn each_kind_names_its_guide() {
        assert_eq!(guide_for(BuildReact), Some("artifact-design"));
        assert_eq!(guide_for(BuildHtml), Some("artifact-design"));
        assert_eq!(guide_for(StyleChange), Some("artifact-design"));
        assert_eq!(guide_for(BuildDoc), Some("artifact-doc"));
        assert_eq!(guide_for(BuildSlides), Some("artifact-slides"));
        assert_eq!(guide_for(FixBug), Some("artifact-fix"));
        assert_eq!(guide_for(Other), None);
    }

    #[test]
    fn the_guides_that_can_be_put_in_a_turn_are_short() {
        for (name, text) in crate::protocol::BUILTIN_GUIDES {
            assert!(
                text.chars().count() <= PRELOAD_MAX_CHARS,
                "{name} is too long to carry in a turn"
            );
        }
        let library = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skills/library");
        for name in [GUIDE_DESIGN, GUIDE_FIX] {
            let folder = library.join(name);
            if !folder.exists() {
                // artifact-fix ships in its own change; it is checked once it is here.
                assert_eq!(name, GUIDE_FIX, "{name} must ship");
                continue;
            }
            let text = std::fs::read_to_string(folder.join("SKILL.local.md"))
                .unwrap_or_else(|e| panic!("{name} needs a SKILL.local.md: {e}"));
            assert!(
                text.chars().count() <= PRELOAD_MAX_CHARS,
                "{name}'s local text is {} characters",
                text.chars().count()
            );
        }
    }

    #[test]
    fn the_preload_says_the_guide_was_read() {
        let t = preload_text("artifact-design", "  Rules.\n");
        assert!(t.starts_with("The `artifact-design` guide, already read for you"));
        assert!(t.ends_with("Rules."));
    }
}
