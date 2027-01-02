//! The Slides model (ADR-0024 Amendment A, A.2, and Amendment G, G.2): a closed JSON schema,
//! `almend.slides/1`, and the validator the host runs on every Slides version before it is
//! stored, whoever wrote it.
//!
//! A deck is a theme from a fixed set and a list of slides. Each slide has one of twelve fixed
//! layouts and only that layout's fields, so a model fills a layout without guessing where text
//! goes and there is no free positioning.
//!
//! As for Docs, the validator parses data, never code, refuses unknown fields and caps every size,
//! and its findings are typed rules with paths of field names, indices and slide ids: **they never
//! repeat any other document text**, because a tool result must not carry text into a chat
//! (ADR-0022 §4). What is stored is the canonical JSON written back from the parsed deck.

use crate::doc::{is_format_char, is_override_char, shape_hint, valid_asset, valid_lang};
use dn_core::artifact::Author;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt;

/// The schema name and version this build writes and reads.
pub const SCHEMA: &str = "almend.slides/1";
/// The fixed themes (G.5), the first being the default the guide suggests.
pub const THEMES: [&str; 12] = [
    "paper",
    "ink",
    "editorial",
    "forest",
    "signal",
    "mist",
    "ledger",
    "bloom",
    "midnight",
    "terminal",
    "clear",
    "plum",
];
/// The fixed layouts (A.2, G.2).
pub const LAYOUTS: [&str; 12] = [
    "title",
    "section",
    "content",
    "two-columns",
    "comparison",
    "image-left",
    "image-right",
    "big-number",
    "quote",
    "agenda",
    "closing",
    "title-only",
];
/// Largest deck JSON (bytes).
pub const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_SLIDES: usize = 100;
/// Longest deck title and language tag (characters).
pub const MAX_DECK_TITLE_CHARS: usize = 200;
pub const MAX_LANG_CHARS: usize = 35;
pub const MAX_ID_CHARS: usize = 40;
/// Text caps per field (characters).
pub const MAX_TITLE_CHARS: usize = 120;
pub const MAX_SUBTITLE_CHARS: usize = 200;
pub const MAX_BULLET_CHARS: usize = 200;
pub const MAX_HEADING_CHARS: usize = 60;
pub const MAX_AGENDA_ITEM_CHARS: usize = 80;
pub const MAX_VALUE_CHARS: usize = 16;
pub const MAX_LABEL_CHARS: usize = 120;
pub const MAX_QUOTE_CHARS: usize = 300;
pub const MAX_CELL_CHARS: usize = 80;
pub const MAX_SERIES_NAME_CHARS: usize = 60;
pub const MAX_CATEGORY_CHARS: usize = 40;
pub const MAX_ALT_CHARS: usize = 1_000;
pub const MAX_NOTES_CHARS: usize = 5_000;
/// Bullets in one list (a style check); beside a chart, fewer fit.
pub const MAX_BULLETS: usize = 6;
pub const MAX_BULLETS_BESIDE_CHART: usize = 4;
pub const MAX_SUB_BULLETS: usize = 3;
pub const MAX_AGENDA_ITEMS: usize = 8;
/// Words of body text on one slide above which a model's write is refused (the guide asks for
/// about 40; a style check).
pub const MAX_BODY_WORDS: usize = 50;
pub const MAX_TABLE_ROWS: usize = 8;
pub const MAX_TABLE_COLUMNS: usize = 6;
pub const MAX_CATEGORIES: usize = 24;
pub const MAX_PIE_CATEGORIES: usize = 12;
pub const MAX_SERIES: usize = 6;
pub const MAX_POINTS: usize = 200;
/// Findings listed in one refusal.
pub const MAX_FINDINGS: usize = 8;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deck {
    pub schema: String,
    pub lang: String,
    pub title: String,
    pub theme: String,
    pub slides: Vec<Slide>,
}

/// One slide: its layout and that layout's fields, and nothing else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "layout", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Slide {
    Title {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Section {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Content {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bullets: Option<Vec<Bullet>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        table: Option<Table>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chart: Option<Chart>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    TwoColumns {
        id: String,
        title: String,
        left: Column,
        right: Column,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Comparison {
        id: String,
        title: String,
        left: Column,
        right: Column,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    ImageLeft {
        id: String,
        title: String,
        image: Image,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bullets: Option<Vec<Bullet>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    ImageRight {
        id: String,
        title: String,
        image: Image,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bullets: Option<Vec<Bullet>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    BigNumber {
        id: String,
        value: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Quote {
        id: String,
        quote: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Agenda {
        id: String,
        title: String,
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    Closing {
        id: String,
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
    TitleOnly {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notes: Option<String>,
    },
}

/// A bullet: plain text, or text with one level of bullets under it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Bullet {
    Text(String),
    WithSub(BulletWithSub),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulletWithSub {
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sub: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Column {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub bullets: Vec<Bullet>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// The image's content hash (64 lowercase hex characters, SHA-256), stored for this artifact.
    pub asset: String,
    pub alt: String,
}

/// The Docs table shape with plain-text cells.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    pub header_rows: u8,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    #[serde(rename = "type")]
    pub kind: ChartKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub alt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub categories: Option<Vec<String>>,
    pub series: Vec<Series>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
    Pie,
    Scatter,
}

/// A data series: `values` (one per category) for bar, line and pie, `points` for scatter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Series {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values: Option<Vec<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 2]>>,
}

/// A rule a deck broke. Each has a stable code and a fixed text, never the deck's own words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    TooLarge,
    NotJson,
    WrongShape,
    NewerSchema,
    UnknownSchema,
    BadLang,
    BadDeckTitle,
    UnknownTheme,
    NoSlides,
    TooManySlides,
    BadId,
    DuplicateId,
    EmptyText,
    TextTooLong,
    BadText,
    ContentNeedsOneBody,
    EmptyList,
    TooManyBullets,
    TooManySubBullets,
    TooManyAgendaItems,
    TooManyWords,
    MissingHeading,
    EmptySlide,
    BadAsset,
    PicturesFromChat,
    BadTable,
    TableTooLarge,
    BadChart,
    ChartTooLarge,
    BadNumber,
}

impl Rule {
    /// The rule's name, stable for tests and the guide.
    pub fn code(self) -> &'static str {
        match self {
            Rule::TooLarge => "too_large",
            Rule::NotJson => "not_json",
            Rule::WrongShape => "wrong_shape",
            Rule::NewerSchema => "newer_schema",
            Rule::UnknownSchema => "unknown_schema",
            Rule::BadLang => "bad_lang",
            Rule::BadDeckTitle => "bad_deck_title",
            Rule::UnknownTheme => "unknown_theme",
            Rule::NoSlides => "no_slides",
            Rule::TooManySlides => "too_many_slides",
            Rule::BadId => "bad_id",
            Rule::DuplicateId => "duplicate_id",
            Rule::EmptyText => "empty_text",
            Rule::TextTooLong => "text_too_long",
            Rule::BadText => "bad_text",
            Rule::ContentNeedsOneBody => "content_needs_one_body",
            Rule::EmptyList => "empty_list",
            Rule::TooManyBullets => "too_many_bullets",
            Rule::TooManySubBullets => "too_many_sub_bullets",
            Rule::TooManyAgendaItems => "too_many_agenda_items",
            Rule::TooManyWords => "too_many_words",
            Rule::MissingHeading => "missing_heading",
            Rule::EmptySlide => "empty_slide",
            Rule::BadAsset => "bad_asset",
            Rule::PicturesFromChat => "pictures_from_chat",
            Rule::BadTable => "bad_table",
            Rule::TableTooLarge => "table_too_large",
            Rule::BadChart => "bad_chart",
            Rule::ChartTooLarge => "chart_too_large",
            Rule::BadNumber => "bad_number",
        }
    }

    /// What the rule asks for, in the words a model reads in the tool result.
    pub fn text(self) -> &'static str {
        match self {
            Rule::TooLarge => "a deck is at most 2 MB of JSON",
            Rule::NotJson => "the deck is not valid JSON",
            Rule::WrongShape => "the deck doesn't have the `almend.slides/1` shape",
            Rule::NewerSchema => "this deck uses a newer schema than this app reads",
            Rule::UnknownSchema => "`schema` must be \"almend.slides/1\"",
            Rule::BadLang => "`lang` is a language tag such as \"en\" or \"pt-BR\"",
            Rule::BadDeckTitle => "the deck's title is 1 to 200 characters on one line",
            Rule::UnknownTheme => {
                "`theme` is one of paper, ink, editorial, forest, signal, mist, ledger, bloom, \
                 midnight, terminal, clear, plum"
            }
            Rule::NoSlides => "a deck has at least one slide",
            Rule::TooManySlides => "a deck holds at most 100 slides",
            Rule::BadId => "a slide's id is 1 to 40 letters, digits, `-` or `_`",
            Rule::DuplicateId => "every slide's id is different",
            Rule::EmptyText => "this text is empty",
            Rule::TextTooLong => "this text is longer than the field allows",
            Rule::BadText => {
                "text is plain, without control characters or invisible direction overrides"
            }
            Rule::ContentNeedsOneBody => {
                "a `content` slide holds `bullets`, a `table`, a `chart`, or `bullets` with a \
                 `chart`"
            }
            Rule::EmptyList => "a list has at least one entry",
            Rule::TooManyBullets => {
                "at most 6 bullets in a list, or 4 beside a chart: split the slide"
            }
            Rule::TooManySubBullets => "a bullet has 1 to 3 bullets under it",
            Rule::TooManyAgendaItems => "an agenda lists at most 8 items",
            Rule::TooManyWords => "about 40 words of body text fit on a slide: split it",
            Rule::MissingHeading => "each column of a `comparison` has a `heading`",
            Rule::EmptySlide => "a `title-only` slide has a `title` or `notes`",
            Rule::PicturesFromChat => {
                "pictures can't be added from a chat yet: keep only the pictures the deck already \
                 has, or use a layout without a picture"
            }
            Rule::BadAsset => {
                "an image's asset is the 64-character SHA-256 hash, in lower case, of a picture \
                 stored for this artifact"
            }
            Rule::BadTable => {
                "a table has `header_rows` 0 or 1 and every row the same number of cells"
            }
            Rule::TableTooLarge => "a slide's table has at most 8 rows and 6 columns",
            Rule::BadChart => {
                "bar, line and pie charts have `categories` and one `values` entry per category; \
                 a pie has one series; scatter has `points` and no `categories`"
            }
            Rule::ChartTooLarge => {
                "a chart has at most 6 series, 24 categories (12 for a pie) and 200 points"
            }
            Rule::BadNumber => "chart numbers are finite, and a pie's are 0 or more, not all 0",
        }
    }
}

/// One finding: where, and which rule. The path is made of field names, indices and the slide's
/// id (which is only letters, digits, `-` and `_`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub rule: Rule,
    /// For a wrong shape: the parser's hint with every quoted value left out.
    pub hint: Option<String>,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() {
            write!(f, "{}", self.rule.text())?;
        } else {
            write!(f, "`{}`: {}", self.path, self.rule.text())?;
        }
        match &self.hint {
            Some(h) => write!(f, ": {h}"),
            None => Ok(()),
        }
    }
}

/// A deck the host accepts, plus the warnings that didn't stop it.
#[derive(Clone, Debug, PartialEq)]
pub struct Checked {
    pub deck: Deck,
    pub warnings: Vec<Finding>,
    /// What the host filled in or read another way (an `id`, a `layout`), for the model to see.
    pub notices: Vec<String>,
}

impl Checked {
    /// The hash of every image the deck names, in order.
    pub fn assets(&self) -> Vec<&str> {
        self.deck
            .slides
            .iter()
            .filter_map(|s| match s {
                Slide::ImageLeft { image, .. } | Slide::ImageRight { image, .. } => {
                    Some(image.asset.as_str())
                }
                _ => None,
            })
            .collect()
    }

    /// The canonical JSON that is stored.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.deck).expect("a Deck always serialises")
    }
}

/// A refusal: up to [`MAX_FINDINGS`] errors (more are dropped), no deck text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub errors: Vec<Finding>,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, e) in self.errors.iter().enumerate() {
            if i > 0 {
                write!(f, "; ")?;
            }
            write!(f, "{e}")?;
        }
        Ok(())
    }
}

/// Parse and check a deck. The style checks (bullets per list, words per slide) are errors for a
/// model's write and warnings for a person's, so a person can always save (A.2, G.2); every other
/// rule is an error for anyone.
pub fn check(bytes: &[u8], author: Author) -> Result<Checked, Refused> {
    check_keeping(bytes, author, &[])
}

/// [`check`], where a model may write a picture layout whose asset is one of `kept`: the
/// pictures the stored deck already has, so a rewrite keeps them (or moves them to another
/// slide). Any other picture from a model is refused.
pub fn check_keeping(bytes: &[u8], author: Author, kept: &[String]) -> Result<Checked, Refused> {
    let refuse = |rule| Refused {
        errors: vec![Finding {
            path: String::new(),
            rule,
            hint: None,
        }],
    };
    if bytes.len() > MAX_JSON_BYTES {
        return Err(refuse(Rule::TooLarge));
    }
    let filled = fill_in(bytes);
    let assumed = &filled.assumed;
    let bytes: &[u8] = &filled.bytes;
    // serde's error text can quote deck text, so it is never shown as it is.
    let deck: Deck = match serde_json::from_slice(bytes) {
        Ok(d) => d,
        Err(e) if e.is_syntax() || e.is_eof() => return Err(refuse(Rule::NotJson)),
        Err(e) => return Err(wrong_shape(bytes, &e, assumed)),
    };
    let mut cx = Cx {
        author,
        kept,
        errors: Vec::new(),
        warnings: Vec::new(),
    };
    cx.deck(&deck);
    if !cx.errors.is_empty() {
        return Err(Refused { errors: cx.errors });
    }
    Ok(Checked {
        deck,
        warnings: cx.warnings,
        notices: filled.notices,
    })
}

/// A deck as it is to be parsed, with what was filled in.
struct Filled<'a> {
    bytes: Cow<'a, [u8]>,
    /// The slides whose layout was assumed, which a refusal says.
    assumed: Vec<usize>,
    /// One line for each thing filled in or read another way, for the model.
    notices: Vec<String>,
}

/// A model often leaves out a slide's `id` and `layout`, which are bookkeeping: a slide without
/// an `id` gets the first free `s<number>`, and one without a `layout` is read from the fields it
/// has ([`infer_layout`]). A layout written another way, or named as a model names a slide of
/// bullets ("bullets", "list", "text"), is read as the layout it means ([`layout_alias`]). The
/// stored deck always has both, and each change is listed in `notices`.
fn fill_in(bytes: &[u8]) -> Filled<'_> {
    let same = || Filled {
        bytes: Cow::Borrowed(bytes),
        assumed: Vec::new(),
        notices: Vec::new(),
    };
    let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return same();
    };
    let Some(slides) = v.get_mut("slides").and_then(|s| s.as_array_mut()) else {
        return same();
    };
    // Too many slides is refused by the checker; nothing is filled in for it.
    if slides.len() > MAX_SLIDES {
        return same();
    }
    let mut next = 1usize;
    let mut taken: std::collections::HashSet<String> = slides
        .iter()
        .filter_map(|s| s.get("id").and_then(|i| i.as_str()).map(str::to_owned))
        .collect();
    let mut assumed = Vec::new();
    let mut notices = Vec::new();
    let mut ids = Vec::new();
    for (i, slide) in slides.iter_mut().enumerate() {
        let Some(o) = slide.as_object_mut() else {
            continue;
        };
        if !o.contains_key("id") {
            while taken.contains(&format!("s{next}")) {
                next += 1;
            }
            let id = format!("s{next}");
            taken.insert(id.clone());
            ids.push(format!("slides[{i}] `{id}`"));
            o.insert("id".into(), serde_json::Value::String(id));
        }
        match o.get("layout").map(|l| l.as_str()) {
            None => {
                let layout = infer_layout(o, i);
                notices.push(format!("slides[{i}]: no `layout`, read as `{layout}`"));
                o.insert("layout".into(), serde_json::Value::String(layout.into()));
                assumed.push(i);
            }
            Some(Some(l)) if !LAYOUTS.contains(&l) => {
                if let Some(known) = layout_alias(l) {
                    // The name is repeated only when it is a plain word.
                    let given = if plain_word(l) {
                        format!(" `{l}`")
                    } else {
                        String::new()
                    };
                    notices.push(format!("slides[{i}]: `layout`{given} read as `{known}`"));
                    o.insert("layout".into(), serde_json::Value::String(known.into()));
                }
            }
            Some(_) => {}
        }
    }
    if !ids.is_empty() {
        notices.push(format!("no `id`, given: {}", ids.join(", ")));
    }
    if notices.is_empty() {
        return same();
    }
    match serde_json::to_vec(&v) {
        Ok(b) => Filled {
            bytes: Cow::Owned(b),
            assumed,
            notices,
        },
        Err(_) => same(),
    }
}

/// A short name made of letters, digits, `-` and `_`: the kind of value an error may repeat.
fn plain_word(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 24
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The layout a slide without one is read as, from the fields it has. A slide with none of a
/// layout's own fields is the opening `title` when it is first and a `section` after that.
fn infer_layout(o: &serde_json::Map<String, serde_json::Value>, i: usize) -> &'static str {
    let has = |k: &str| o.contains_key(k);
    if has("bullets") || has("table") || has("chart") {
        "content"
    } else if has("left") && has("right") {
        "two-columns"
    } else if has("quote") {
        "quote"
    } else if has("value") {
        "big-number"
    } else if has("items") {
        "agenda"
    } else if i == 0 {
        "title"
    } else {
        "section"
    }
}

/// The layout a model's name for one means, or `None`.
fn layout_alias(name: &str) -> Option<&'static str> {
    let n: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c == '_' || c == ' ' { '-' } else { c })
        .collect();
    if let Some(l) = LAYOUTS.iter().find(|l| **l == n) {
        return Some(l);
    }
    Some(match n.as_str() {
        "bullets" | "bullet" | "bullet-points" | "bulleted" | "list" | "text" | "body"
        | "paragraph" | "points" | "chart" | "table" => "content",
        "cover" | "intro" | "title-slide" | "opening" => "title",
        "two-column" | "columns" | "2-columns" => "two-columns",
        "number" | "stat" | "stats" | "big-stat" | "metric" => "big-number",
        "end" | "thanks" | "thank-you" | "outro" => "closing",
        "divider" | "chapter" => "section",
        _ => return None,
    })
}

/// The finding for a deck the parser refused: the first slide that doesn't parse, by its place
/// and its layout when that is one of ours, with the parser's hint (which, for an unknown field,
/// lists the fields that layout takes).
fn wrong_shape(bytes: &[u8], whole: &serde_json::Error, assumed: &[usize]) -> Refused {
    let mut path = String::new();
    let mut hint = shape_hint(&whole.to_string());
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(slides) = v.get("slides").and_then(|s| s.as_array())
        && let Some((i, e)) = slides.iter().enumerate().find_map(|(i, s)| {
            serde_json::from_value::<Slide>(s.clone())
                .err()
                .map(|e| (i, e))
        })
    {
        path = format!("slides[{i}]");
        hint = shape_hint(&e.to_string());
        let layout = slides[i].get("layout").and_then(|t| t.as_str());
        if !slides[i].is_object() {
            hint = Some(format!(
                "`{path}` must be an object with a `layout` (one of {}) and that layout's fields",
                layout_list()
            ));
        } else if let Some(l) = layout.filter(|l| LAYOUTS.contains(l)) {
            hint = Some(match hint {
                Some(h) => format!("a `{l}` slide: {h}"),
                None => format!("a `{l}` slide"),
            });
            if assumed.contains(&i) {
                hint = Some(format!(
                    "no `layout` was given, so it was read as `{l}`; give one of {}; {}",
                    layout_list(),
                    hint.unwrap_or_default()
                ));
            }
        } else {
            // A layout that isn't one of ours: say which value, when it is a plain word, and
            // name the ones that are.
            let given = layout
                .filter(|l| plain_word(l))
                .map(|l| format!(" is `{l}`; use one of"))
                .unwrap_or_else(|| " must be one of".into());
            hint = Some(format!("`{path}.layout`{given} {}", layout_list()));
        }
    }
    Refused {
        errors: vec![Finding {
            path,
            rule: Rule::WrongShape,
            hint,
        }],
    }
}

/// The layouts, as backticked names for an error.
fn layout_list() -> String {
    LAYOUTS
        .iter()
        .map(|l| format!("`{l}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

struct Cx<'a> {
    author: Author,
    kept: &'a [String],
    errors: Vec<Finding>,
    warnings: Vec<Finding>,
}

impl Cx<'_> {
    fn err(&mut self, path: &str, rule: Rule) {
        if self.errors.len() < MAX_FINDINGS {
            self.errors.push(Finding {
                path: path.to_owned(),
                rule,
                hint: None,
            });
        }
    }

    /// A style rule: an error for a model, a warning otherwise.
    fn style(&mut self, path: &str, rule: Rule) {
        if self.author == Author::Model {
            self.err(path, rule);
        } else if self.warnings.len() < MAX_FINDINGS {
            self.warnings.push(Finding {
                path: path.to_owned(),
                rule,
                hint: None,
            });
        }
    }

    /// Text on a slide: not empty, within `max` characters, no control characters (a line break
    /// and a tab only in notes) and no invisible direction overrides.
    fn text(&mut self, s: &str, path: &str, max: usize) {
        let notes = max == MAX_NOTES_CHARS;
        if s.trim().is_empty() {
            self.err(path, Rule::EmptyText);
        } else if s.chars().count() > max {
            self.err(path, Rule::TextTooLong);
        } else if s.chars().any(|c| {
            (c.is_control() && !(notes && (c == '\n' || c == '\t'))) || is_override_char(c)
        }) {
            self.err(path, Rule::BadText);
        }
    }

    fn opt_text(&mut self, s: &Option<String>, path: &str, max: usize) {
        if let Some(s) = s {
            self.text(s, path, max);
        }
    }

    fn deck(&mut self, d: &Deck) {
        if d.schema != SCHEMA {
            let newer = d
                .schema
                .strip_prefix("almend.slides/")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n > 1);
            let rule = if newer {
                Rule::NewerSchema
            } else {
                Rule::UnknownSchema
            };
            self.err("schema", rule);
            return;
        }
        if !valid_lang(&d.lang) || d.lang.len() > MAX_LANG_CHARS {
            self.err("lang", Rule::BadLang);
        }
        if d.title.trim().is_empty()
            || d.title.chars().count() > MAX_DECK_TITLE_CHARS
            || d.title.chars().any(|c| c.is_control() || is_format_char(c))
        {
            self.err("title", Rule::BadDeckTitle);
        }
        if !THEMES.contains(&d.theme.as_str()) {
            self.err("theme", Rule::UnknownTheme);
        }
        if d.slides.is_empty() {
            self.err("slides", Rule::NoSlides);
            return;
        }
        if d.slides.len() > MAX_SLIDES {
            self.err("slides", Rule::TooManySlides);
            return;
        }
        let mut ids = HashSet::new();
        for (i, s) in d.slides.iter().enumerate() {
            let id = slide_id(s);
            let p = if valid_id(id) {
                format!("slides[{i}] ({id})")
            } else {
                self.err(&format!("slides[{i}].id"), Rule::BadId);
                format!("slides[{i}]")
            };
            if valid_id(id) && !ids.insert(id) {
                self.err(&format!("{p}.id"), Rule::DuplicateId);
            }
            self.slide(s, &p);
        }
    }

    fn slide(&mut self, s: &Slide, p: &str) {
        let f = |field: &str| format!("{p}.{field}");
        let mut words = 0;
        match s {
            Slide::Title {
                title,
                subtitle,
                notes,
                ..
            }
            | Slide::Section {
                title,
                subtitle,
                notes,
                ..
            }
            | Slide::Closing {
                title,
                subtitle,
                notes,
                ..
            } => {
                self.text(title, &f("title"), MAX_TITLE_CHARS);
                self.opt_text(subtitle, &f("subtitle"), MAX_SUBTITLE_CHARS);
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::Content {
                title,
                bullets,
                table,
                chart,
                notes,
                ..
            } => {
                self.text(title, &f("title"), MAX_TITLE_CHARS);
                match (bullets, table, chart) {
                    (Some(_), None, None)
                    | (None, Some(_), None)
                    | (None, None, Some(_))
                    | (Some(_), None, Some(_)) => {}
                    _ => self.err(p, Rule::ContentNeedsOneBody),
                }
                if let Some(b) = bullets {
                    let max = if chart.is_some() {
                        MAX_BULLETS_BESIDE_CHART
                    } else {
                        MAX_BULLETS
                    };
                    words += self.bullets(b, &f("bullets"), max);
                }
                if let Some(t) = table {
                    self.table(t, &f("table"));
                }
                if let Some(c) = chart {
                    self.chart(c, &f("chart"));
                }
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::TwoColumns {
                title,
                left,
                right,
                notes,
                ..
            }
            | Slide::Comparison {
                title,
                left,
                right,
                notes,
                ..
            } => {
                let comparison = matches!(s, Slide::Comparison { .. });
                self.text(title, &f("title"), MAX_TITLE_CHARS);
                for (c, name) in [(left, "left"), (right, "right")] {
                    match &c.heading {
                        Some(h) => self.text(h, &f(&format!("{name}.heading")), MAX_HEADING_CHARS),
                        None if comparison => self.err(&f(name), Rule::MissingHeading),
                        None => {}
                    }
                    words += self.bullets(&c.bullets, &f(&format!("{name}.bullets")), MAX_BULLETS);
                }
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::ImageLeft {
                title,
                image,
                bullets,
                notes,
                ..
            }
            | Slide::ImageRight {
                title,
                image,
                bullets,
                notes,
                ..
            } => {
                self.text(title, &f("title"), MAX_TITLE_CHARS);
                // A model has no way to store a new picture for a deck yet; a person's edit can,
                // and a rewrite keeps the pictures the deck already has.
                if self.author == Author::Model && !self.kept.contains(&image.asset) {
                    self.err(&f("layout"), Rule::PicturesFromChat);
                }
                if !valid_asset(&image.asset) {
                    self.err(&f("image.asset"), Rule::BadAsset);
                }
                self.text(&image.alt, &f("image.alt"), MAX_ALT_CHARS);
                if let Some(b) = bullets {
                    words += self.bullets(b, &f("bullets"), MAX_BULLETS);
                }
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::BigNumber {
                value,
                label,
                source,
                notes,
                ..
            } => {
                self.text(value, &f("value"), MAX_VALUE_CHARS);
                self.text(label, &f("label"), MAX_LABEL_CHARS);
                self.opt_text(source, &f("source"), MAX_LABEL_CHARS);
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::Quote {
                quote, by, notes, ..
            } => {
                self.text(quote, &f("quote"), MAX_QUOTE_CHARS);
                self.opt_text(by, &f("by"), MAX_LABEL_CHARS);
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::Agenda {
                title,
                items,
                notes,
                ..
            } => {
                self.text(title, &f("title"), MAX_TITLE_CHARS);
                if items.is_empty() {
                    self.err(&f("items"), Rule::EmptyList);
                } else if items.len() > MAX_AGENDA_ITEMS {
                    self.err(&f("items"), Rule::TooManyAgendaItems);
                }
                for (i, it) in items.iter().enumerate() {
                    self.text(it, &f(&format!("items[{i}]")), MAX_AGENDA_ITEM_CHARS);
                    words += it.split_whitespace().count();
                }
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
            Slide::TitleOnly { title, notes, .. } => {
                if title.is_none() && notes.is_none() {
                    self.style(p, Rule::EmptySlide);
                }
                self.opt_text(title, &f("title"), MAX_TITLE_CHARS);
                self.opt_text(notes, &f("notes"), MAX_NOTES_CHARS);
            }
        }
        if words > MAX_BODY_WORDS {
            self.style(p, Rule::TooManyWords);
        }
    }

    /// Checks a list of bullets and returns its word count.
    fn bullets(&mut self, list: &[Bullet], path: &str, max: usize) -> usize {
        if list.is_empty() {
            self.err(path, Rule::EmptyList);
            return 0;
        }
        if list.len() > max {
            self.style(path, Rule::TooManyBullets);
        }
        let mut words = 0;
        for (i, b) in list.iter().enumerate() {
            let p = format!("{path}[{i}]");
            match b {
                Bullet::Text(t) => {
                    self.text(t, &p, MAX_BULLET_CHARS);
                    words += t.split_whitespace().count();
                }
                Bullet::WithSub(BulletWithSub { text, sub }) => {
                    self.text(text, &format!("{p}.text"), MAX_BULLET_CHARS);
                    words += text.split_whitespace().count();
                    if sub.len() > MAX_SUB_BULLETS {
                        self.err(&format!("{p}.sub"), Rule::TooManySubBullets);
                    }
                    for (j, s) in sub.iter().enumerate() {
                        self.text(s, &format!("{p}.sub[{j}]"), MAX_BULLET_CHARS);
                        words += s.split_whitespace().count();
                    }
                }
            }
        }
        words
    }

    fn table(&mut self, t: &Table, path: &str) {
        let columns = t.rows.first().map_or(0, Vec::len);
        if t.header_rows > 1
            || t.rows.is_empty()
            || columns == 0
            || t.rows.iter().any(|r| r.len() != columns)
        {
            self.err(path, Rule::BadTable);
            return;
        }
        if t.rows.len() > MAX_TABLE_ROWS || columns > MAX_TABLE_COLUMNS {
            self.err(path, Rule::TableTooLarge);
            return;
        }
        for (r, row) in t.rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                // An empty cell is fine in a table; only its size and characters are checked.
                if !cell.is_empty() {
                    self.text(cell, &format!("{path}.rows[{r}][{c}]"), MAX_CELL_CHARS);
                }
            }
        }
    }

    fn chart(&mut self, c: &Chart, path: &str) {
        self.opt_text(&c.title, &format!("{path}.title"), MAX_TITLE_CHARS);
        self.text(&c.alt, &format!("{path}.alt"), MAX_ALT_CHARS);
        if c.series.is_empty() {
            self.err(&format!("{path}.series"), Rule::BadChart);
            return;
        }
        if c.series.len() > MAX_SERIES {
            self.err(&format!("{path}.series"), Rule::ChartTooLarge);
            return;
        }
        for (i, s) in c.series.iter().enumerate() {
            self.text(
                &s.name,
                &format!("{path}.series[{i}].name"),
                MAX_SERIES_NAME_CHARS,
            );
        }
        if c.kind == ChartKind::Scatter {
            if c.categories.is_some() {
                self.err(&format!("{path}.categories"), Rule::BadChart);
            }
            for (i, s) in c.series.iter().enumerate() {
                let p = format!("{path}.series[{i}]");
                match (&s.values, &s.points) {
                    (None, Some(pts)) if !pts.is_empty() => {
                        if pts.len() > MAX_POINTS {
                            self.err(&format!("{p}.points"), Rule::ChartTooLarge);
                        } else if pts.iter().flatten().any(|v| !v.is_finite()) {
                            self.err(&format!("{p}.points"), Rule::BadNumber);
                        }
                    }
                    _ => self.err(&p, Rule::BadChart),
                }
            }
            return;
        }
        let Some(cats) = &c.categories else {
            self.err(&format!("{path}.categories"), Rule::BadChart);
            return;
        };
        let pie = c.kind == ChartKind::Pie;
        let max = if pie {
            MAX_PIE_CATEGORIES
        } else {
            MAX_CATEGORIES
        };
        if cats.is_empty() || (pie && c.series.len() != 1) {
            self.err(path, Rule::BadChart);
            return;
        }
        if cats.len() > max {
            self.err(&format!("{path}.categories"), Rule::ChartTooLarge);
            return;
        }
        for (i, cat) in cats.iter().enumerate() {
            self.text(cat, &format!("{path}.categories[{i}]"), MAX_CATEGORY_CHARS);
        }
        for (i, s) in c.series.iter().enumerate() {
            let p = format!("{path}.series[{i}]");
            match (&s.values, &s.points) {
                (Some(v), None) if v.len() == cats.len() => {
                    if v.iter().any(|x| !x.is_finite())
                        || (pie && (v.iter().any(|x| *x < 0.0) || v.iter().all(|x| *x == 0.0)))
                    {
                        self.err(&format!("{p}.values"), Rule::BadNumber);
                    }
                }
                _ => self.err(&p, Rule::BadChart),
            }
        }
    }
}

fn slide_id(s: &Slide) -> &str {
    match s {
        Slide::Title { id, .. }
        | Slide::Section { id, .. }
        | Slide::Content { id, .. }
        | Slide::TwoColumns { id, .. }
        | Slide::Comparison { id, .. }
        | Slide::ImageLeft { id, .. }
        | Slide::ImageRight { id, .. }
        | Slide::BigNumber { id, .. }
        | Slide::Quote { id, .. }
        | Slide::Agenda { id, .. }
        | Slide::Closing { id, .. }
        | Slide::TitleOnly { id, .. } => id,
    }
}

fn valid_id(s: &str) -> bool {
    (1..=MAX_ID_CHARS).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// Text that must never come back in a finding.
    const CANARY: &str = "CANARY-7f3a";

    /// G.2's example deck, one slide of every layout added.
    fn deck() -> Value {
        json!({"schema": SCHEMA, "title": "Acme Robotics: seed round", "lang": "en", "theme": "paper",
         "slides": [
          {"id": "s1", "layout": "title", "title": "Acme Robotics", "subtitle": "Seed round · December 2026", "notes": "20 minutes,\nthen questions."},
          {"id": "s2", "layout": "content", "title": "Picking errors cost warehouses 12% of orders",
           "bullets": ["Every wrong pick is a return and a refund", {"text": "Labour is short everywhere", "sub": ["1.2 million open roles in the EU"]}]},
          {"id": "s3", "layout": "big-number", "value": "€4.1B", "label": "lost to picking errors in the EU each year", "source": "Sector survey, 2025"},
          {"id": "s4", "layout": "content", "title": "Revenue grows 3× a year",
           "chart": {"type": "bar", "title": "Revenue, € thousands", "alt": "Revenue rose from 120 in 2024 to 410 in 2025",
                     "categories": ["2024", "2025", "2026 (forecast)"], "series": [{"name": "Revenue", "values": [120, 410, 1250]}]}},
          {"id": "s5", "layout": "two-columns", "title": "Why now",
           "left": {"heading": "Then", "bullets": ["Fixed robots", "Six-month installs"]},
           "right": {"bullets": ["Mobile arms", "Live in a week"]}},
          {"id": "s6", "layout": "quote", "quote": "We cut mis-picks by 80% in the first month.", "by": "Operations lead"},
          {"id": "s7", "layout": "section", "title": "The plan"},
          {"id": "s8", "layout": "comparison", "title": "Us and them",
           "left": {"heading": "Us", "bullets": ["A week"]}, "right": {"heading": "Them", "bullets": ["Six months"]}},
          {"id": "s9", "layout": "image-right", "title": "The arm", "image": {"asset": "a".repeat(64), "alt": "A robot arm"}},
          {"id": "s10", "layout": "agenda", "title": "Today", "items": ["Problem", "Product", "Ask"]},
          {"id": "s11", "layout": "content", "title": "Plans",
           "table": {"header_rows": 1, "rows": [["Plan", "Sites"], ["Pilot", ""], ["Seed", "40"]]}},
          {"id": "s12", "layout": "content", "title": "Share", "bullets": ["Most of it is ours"],
           "chart": {"type": "pie", "alt": "Our share is 60%", "categories": ["Us", "Rest"], "series": [{"name": "Share", "values": [60, 40]}]}},
          {"id": "s13", "layout": "content", "title": "Speed and size",
           "chart": {"type": "scatter", "alt": "Bigger sites pick faster", "series": [{"name": "Sites", "points": [[1, 2], [3, 4.5]]}]}},
          {"id": "s14", "layout": "title-only", "title": "Questions"},
          {"id": "s16", "layout": "image-left", "title": "The site", "image": {"asset": "b".repeat(64), "alt": "A warehouse"}, "bullets": ["Live in a week"]},
          {"id": "s15", "layout": "closing", "title": "€2M to reach 40 sites", "subtitle": "hello@acme.example"}]})
    }

    fn run(v: &Value, author: Author) -> Result<Checked, Refused> {
        check(v.to_string().as_bytes(), author)
    }

    fn codes(r: Result<Checked, Refused>) -> Vec<&'static str> {
        r.expect_err("refused")
            .errors
            .iter()
            .map(|f| f.rule.code())
            .collect()
    }

    fn with(slide: Value) -> Value {
        let mut d = deck();
        d["slides"] = json!([slide]);
        d
    }

    #[test]
    fn every_layout_is_accepted_and_stored_as_canonical_json() {
        // Written by a person: the deck has pictures, which a model can't add.
        let ok = run(&deck(), Author::User).unwrap();
        assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
        assert_eq!(ok.deck.slides.len(), 16);
        let names: Vec<String> = deck()["slides"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["layout"].as_str().unwrap().to_owned())
            .collect();
        for l in LAYOUTS {
            assert!(names.iter().any(|n| n == l), "the example lacks {l}");
        }
        // The stored JSON reads back the same, and an absent optional field stays absent.
        let again = check(ok.to_json().as_bytes(), Author::User).unwrap();
        assert_eq!(again.deck, ok.deck);
        assert!(!ok.to_json().contains("null"));
        assert_eq!(
            ok.assets(),
            vec!["a".repeat(64).as_str(), "b".repeat(64).as_str()]
        );
    }

    #[test]
    fn the_deck_fields_are_checked() {
        for (field, value, code) in [
            ("schema", json!("almend.slides/2"), "newer_schema"),
            ("schema", json!("almend.doc/1"), "unknown_schema"),
            ("lang", json!("english!"), "bad_lang"),
            ("title", json!(" "), "bad_deck_title"),
            ("theme", json!("neon"), "unknown_theme"),
            ("slides", json!([]), "no_slides"),
        ] {
            let mut d = deck();
            d[field] = value;
            assert_eq!(codes(run(&d, Author::User)), [code], "{field}");
        }
        let mut d = deck();
        d["slides"] = Value::Array(vec![
            json!({"id": "x", "layout": "section", "title": "T"});
            101
        ]);
        assert_eq!(codes(run(&d, Author::User)), ["too_many_slides"]);
        for t in THEMES {
            let mut d = deck();
            d["theme"] = json!(t);
            assert!(run(&d, Author::User).is_ok(), "{t}");
        }
    }

    #[test]
    fn ids_are_plain_and_different() {
        for bad in ["", "a b", "é", &"x".repeat(41)] {
            let v = with(json!({"id": bad, "layout": "section", "title": "T"}));
            assert_eq!(codes(run(&v, Author::User)), ["bad_id"], "{bad:?}");
        }
        let mut d = deck();
        d["slides"] = json!([{"id": "a", "layout": "section", "title": "T"}, {"id": "a", "layout": "section", "title": "U"}]);
        assert_eq!(codes(run(&d, Author::User)), ["duplicate_id"]);
    }

    #[test]
    fn a_layout_takes_only_its_own_fields_and_the_error_lists_them() {
        let v = with(json!({"id": "s1", "layout": "quote", "quote": CANARY, "chart": {}}));
        let e = run(&v, Author::Model).unwrap_err();
        assert_eq!(e.errors[0].rule, Rule::WrongShape);
        let msg = e.to_string();
        assert!(
            msg.contains("slides[0]") && msg.contains("a `quote` slide"),
            "{msg}"
        );
        assert!(msg.contains("`quote`") && msg.contains("`by`"), "{msg}");
        assert!(!msg.contains(CANARY), "{msg}");
        // An unknown layout and a missing required field are shape errors too.
        for s in [
            json!({"id": "s1", "layout": "hero", "title": CANARY}),
            json!({"id": "s1", "layout": "content"}),
            json!({"id": "s1", "layout": "agenda", "title": "T"}),
        ] {
            let e = run(&with(s), Author::Model).unwrap_err();
            assert_eq!(e.errors[0].rule, Rule::WrongShape);
            assert!(!e.to_string().contains(CANARY));
        }
        // Not JSON, and too large.
        assert_eq!(codes(check(b"{", Author::User)), ["not_json"]);
        assert_eq!(
            codes(check(&vec![b' '; MAX_JSON_BYTES + 1], Author::User)),
            ["too_large"]
        );
    }

    /// What a model wrote for "a presentation to explain an LLM to normal people": a title and a
    /// `body` on each slide, no `id`, no `layout`.
    fn titles_and_bodies() -> Value {
        json!({"schema": SCHEMA, "lang": "en", "title": "LLMs for everyone", "theme": "paper", "slides": [
            {"title": "What is an LLM?", "body": CANARY},
            {"title": "How it learns", "body": CANARY}]})
    }

    #[test]
    fn a_deck_of_titles_and_bodies_is_refused_with_what_to_change() {
        let e = run(&titles_and_bodies(), Author::Model).unwrap_err();
        let msg = e.to_string();
        assert_eq!(e.errors[0].rule, Rule::WrongShape);
        // Where, what was assumed for the missing `layout`, the layouts to choose from, and what
        // that layout takes instead of `body`.
        assert!(msg.contains("slides[0]"), "{msg}");
        assert!(
            msg.contains("no `layout` was given, so it was read as `title`"),
            "{msg}"
        );
        for l in LAYOUTS {
            assert!(msg.contains(&format!("`{l}`")), "{l}: {msg}");
        }
        assert!(
            msg.contains("an unknown field; expected one of `id`, `title`, `subtitle`, `notes`"),
            "{msg}"
        );
        assert!(!msg.contains(CANARY), "{msg}");
    }

    #[test]
    fn that_deck_with_its_text_in_fields_the_layouts_take_is_accepted() {
        let mut d = titles_and_bodies();
        d["slides"] = json!([
            {"title": "What is an LLM?", "subtitle": "A short guide"},
            {"title": "How it learns", "bullets": ["It reads a great deal of text", "It learns which words follow which"]}]);
        let ok = run(&d, Author::Model).unwrap();
        assert_eq!(ok.deck.slides.len(), 2);
        let stored: Value = serde_json::from_str(&ok.to_json()).unwrap();
        assert_eq!(stored["slides"][0]["layout"], "title");
        assert_eq!(stored["slides"][0]["id"], "s1");
        assert_eq!(stored["slides"][1]["layout"], "content");
        assert_eq!(stored["slides"][1]["id"], "s2");
    }

    #[test]
    fn a_missing_id_gets_the_first_free_one_and_a_given_id_is_kept() {
        let mut d = deck();
        d["slides"] = json!([
            {"id": "s2", "layout": "section", "title": "One"},
            {"layout": "section", "title": "Two"},
            {"layout": "section", "title": "Three"}]);
        let ok = run(&d, Author::Model).unwrap();
        let ids: Vec<String> = ok
            .deck
            .slides
            .iter()
            .map(|s| {
                serde_json::to_value(s).unwrap()["id"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(ids, ["s2", "s1", "s3"]);
    }

    #[test]
    fn a_title_slide_and_a_bullets_slide_with_a_model_s_own_layout_name_is_accepted() {
        // A later attempt: an id and a layout on the first slide, bullets on the second.
        for second in [
            json!({"id": "what", "bullets": ["It reads text", "It predicts words"], "title": "What it does"}),
            json!({"id": "what", "layout": "bullets", "title": "What it does", "bullets": ["a"]}),
            json!({"id": "what", "layout": "List", "title": "What it does", "bullets": ["a"]}),
            json!({"id": "what", "layout": "text", "title": "What it does", "bullets": ["a"]}),
            json!({"id": "what", "layout": "two_columns", "title": "T", "left": {"bullets": ["a"]}, "right": {"bullets": ["b"]}}),
        ] {
            let mut d = deck();
            d["slides"] = json!([{"id": "intro", "layout": "title", "title": "LLMs", "subtitle": "A guide"}, second]);
            let ok = run(&d, Author::Model).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(ok.deck.slides.len(), 2);
        }
        let mut d = deck();
        d["slides"] = json!([{"layout": "title", "title": "LLMs"}, {"layout": "bullets", "title": "T", "bullets": ["a"]}]);
        let stored: Value =
            serde_json::from_str(&run(&d, Author::Model).unwrap().to_json()).unwrap();
        assert_eq!(stored["slides"][1]["layout"], "content");
    }

    #[test]
    fn a_layout_is_inferred_from_the_fields_present() {
        let mut d = deck();
        d["slides"] = json!([
            {"title": "T", "left": {"bullets": ["a"]}, "right": {"bullets": ["b"]}},
            {"quote": "Q"},
            {"value": "4", "label": "L"},
            {"title": "A", "items": ["x"]},
            {"title": "C", "bullets": ["a"]}]);
        let ok = run(&d, Author::Model).unwrap_or_else(|e| panic!("{e}"));
        let l: Vec<String> = ok
            .deck
            .slides
            .iter()
            .map(|s| {
                serde_json::to_value(s).unwrap()["layout"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(
            l,
            ["two-columns", "quote", "big-number", "agenda", "content"]
        );
    }

    #[test]
    fn an_unknown_layout_is_named_and_the_layouts_listed() {
        let v = with(json!({"id": "s1", "layout": "hero", "title": "T"}));
        let msg = run(&v, Author::Model).unwrap_err().to_string();
        assert!(
            msg.contains("`slides[0].layout` is `hero`; use one of"),
            "{msg}"
        );
        assert!(
            msg.contains("`title-only`") && !msg.contains("unknown type"),
            "{msg}"
        );
        // A value that isn't a plain word is not repeated.
        let v = with(json!({"id": "s1", "layout": "a secret sentence", "title": "T"}));
        let msg = run(&v, Author::Model).unwrap_err().to_string();
        assert!(
            msg.contains("`slides[0].layout` must be one of") && !msg.contains(CANARY),
            "{msg}"
        );
    }

    #[test]
    fn too_many_slides_are_refused_without_filling_anything_in() {
        let mut d = deck();
        d["slides"] = Value::Array((0..=MAX_SLIDES).map(|_| json!({"title": "T"})).collect());
        assert_eq!(codes(run(&d, Author::Model)), ["wrong_shape"]);
    }

    /// Whether `v` fits the part of JSON Schema that `deck_schema` uses.
    fn conforms(v: &Value, schema: &Value, at: &str) -> Result<(), String> {
        if let Some(c) = schema.get("const") {
            return if v == c {
                Ok(())
            } else {
                Err(format!("{at}: not {c}"))
            };
        }
        if let Some(e) = schema.get("enum").and_then(|e| e.as_array()) {
            return if e.contains(v) {
                Ok(())
            } else {
                Err(format!("{at}: {v} is not in the enum"))
            };
        }
        if let Some(any) = schema.get("anyOf").and_then(|a| a.as_array()) {
            return if any.iter().any(|s| conforms(v, s, at).is_ok()) {
                Ok(())
            } else {
                Err(format!("{at}: fits none of the alternatives"))
            };
        }
        let ty = schema.get("type").and_then(|t| t.as_str()).unwrap_or("");
        let ok = match ty {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "number" => v.is_number(),
            "integer" => v.is_i64() || v.is_u64(),
            _ => true,
        };
        if !ok {
            return Err(format!("{at}: not a {ty}"));
        }
        if let (Some(o), Some(props)) = (
            v.as_object(),
            schema.get("properties").and_then(|p| p.as_object()),
        ) {
            for (k, x) in o {
                match props.get(k) {
                    Some(sub) => conforms(x, sub, &format!("{at}.{k}"))?,
                    None if schema.get("additionalProperties") == Some(&json!(false)) => {
                        return Err(format!("{at}: `{k}` is not in the schema"));
                    }
                    None => {}
                }
            }
            for r in schema
                .get("required")
                .and_then(|r| r.as_array())
                .into_iter()
                .flatten()
            {
                if !o.contains_key(r.as_str().unwrap()) {
                    return Err(format!("{at}: `{r}` is required"));
                }
            }
        }
        if let (Some(a), Some(items)) = (v.as_array(), schema.get("items")) {
            for (i, x) in a.iter().enumerate() {
                conforms(x, items, &format!("{at}[{i}]"))?;
            }
        }
        Ok(())
    }

    #[test]
    fn the_tool_schema_and_the_checker_agree() {
        let schema = crate::protocol::deck_schema("d");
        // Every writable layout's slide in the reference deck fits the schema and is accepted.
        let writable: Vec<String> = schema["properties"]["slides"]["items"]["properties"]["layout"]
            ["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l.as_str().unwrap().to_owned())
            .collect();
        assert!(writable.iter().all(|l| LAYOUTS.contains(&l.as_str())));
        assert_eq!(
            writable.len(),
            LAYOUTS.len() - 2,
            "all but the two with a picture"
        );
        let mut d = deck();
        let kept: Vec<Value> = d["slides"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| writable.iter().any(|l| s["layout"] == json!(l)))
            .cloned()
            .collect();
        for l in &writable {
            assert!(
                kept.iter().any(|s| s["layout"] == json!(l)),
                "the reference deck has a {l} slide"
            );
        }
        d["slides"] = Value::Array(kept);
        if let Err(e) = conforms(&d, &schema, "deck") {
            panic!("{e}");
        }
        run(&d, Author::Model).unwrap_or_else(|e| panic!("{e}"));
        // A scatter chart and a bullet with no `sub` are in the schema and accepted.
        d["slides"] = json!([{"layout": "content", "title": "T", "bullets": [{"text": "a"}],}]);
        conforms(&d, &schema, "deck").unwrap();
        run(&d, Author::Model).unwrap();
        d["slides"] = json!([{"layout": "content", "title": "T", "chart": {"type": "scatter", "alt": "A", "series": [{"name": "n", "points": [[1, 2], [3, 4]]}]}}]);
        conforms(&d, &schema, "deck").unwrap();
        run(&d, Author::Model).unwrap_or_else(|e| panic!("{e}"));
        // Fields the checker refuses are refused by the schema too: `body`, a picture layout.
        d["slides"] = json!([{"layout": "content", "title": "T", "body": "x"}]);
        assert!(conforms(&d, &schema, "deck").is_err());
        d["slides"] = json!([{"layout": "image-left", "title": "T"}]);
        assert!(conforms(&d, &schema, "deck").is_err());
    }

    #[test]
    fn a_bullet_with_no_sub_is_a_plain_bullet_and_is_stored_without_one() {
        let v = with(
            json!({"id": "s1", "layout": "content", "title": "T", "bullets": [{"text": "a"}]}),
        );
        let ok = run(&v, Author::Model).unwrap();
        let stored: Value = serde_json::from_str(&ok.to_json()).unwrap();
        assert_eq!(stored["slides"][0]["bullets"][0], json!({"text": "a"}));
    }

    #[test]
    fn what_was_filled_in_or_read_another_way_is_listed() {
        let mut d = deck();
        d["slides"] = json!([
            {"layout": "title", "title": "T"},
            {"layout": "List", "title": "A", "bullets": ["a"]},
            {"title": "Only a title"},
            {"title": "C", "bullets": ["a"]}]);
        let ok = run(&d, Author::Model).unwrap();
        let n = ok.notices.join("\n");
        assert!(
            n.contains("slides[1]: `layout` `List` read as `content`"),
            "{n}"
        );
        assert!(
            n.contains("slides[2]: no `layout`, read as `section`"),
            "{n}"
        );
        assert!(
            n.contains("slides[3]: no `layout`, read as `content`"),
            "{n}"
        );
        assert!(n.contains("no `id`, given: slides[0] `s1`"), "{n}");
        // A deck that needed nothing has no notices.
        assert!(run(&deck(), Author::User).unwrap().notices.is_empty());
    }

    #[test]
    fn odd_layouts_and_slides_are_refused_with_a_clear_message_and_never_panic() {
        for layout in [
            json!(null),
            json!(7),
            json!(""),
            json!("ＬＩＳＴ"),
            json!("bullets\u{202e}"),
            json!(["title"]),
        ] {
            let v = with(json!({"id": "s1", "layout": layout, "title": "T"}));
            let msg = run(&v, Author::Model).unwrap_err().to_string();
            assert!(
                msg.contains("`slides[0].layout`") && msg.contains("`title-only`"),
                "{layout}: {msg}"
            );
            assert!(
                !msg.contains("is ``") && !msg.contains('\u{202e}'),
                "{layout}: {msg}"
            );
        }
        // Not an object.
        for slide in [json!("a slide"), json!(3), json!(null), json!([1])] {
            let msg = run(&with(slide), Author::Model).unwrap_err().to_string();
            assert!(msg.contains("must be an object with a `layout`"), "{msg}");
        }
        // Names with spaces, capitals and padding are read as the layout they mean, and say so.
        for (name, layout) in [
            ("  Bullets ", "content"),
            ("BULLET POINTS", "content"),
            ("Title_Only", "title-only"),
        ] {
            let v = with(json!({"id": "s1", "layout": name, "title": "T", "bullets": ["a"]}));
            if layout == "title-only" {
                // `title-only` takes no bullets: the name is read, then the slide is refused.
                let msg = run(&v, Author::Model).unwrap_err().to_string();
                assert!(msg.contains("a `title-only` slide"), "{name}: {msg}");
                continue;
            }
            let ok = run(&v, Author::Model).unwrap_or_else(|e| panic!("{name}: {e}"));
            let stored: Value = serde_json::from_str(&ok.to_json()).unwrap();
            assert_eq!(stored["slides"][0]["layout"], layout, "{name}");
            assert!(
                ok.notices
                    .iter()
                    .any(|n| n.contains("slides[0]") && n.contains(&format!("read as `{layout}`"))),
                "{name}: {:?}",
                ok.notices
            );
        }
        // The broad names are not guessed at.
        for name in ["slide", "default", "final"] {
            let v = with(json!({"id": "s1", "layout": name, "title": "T"}));
            let msg = run(&v, Author::Model).unwrap_err().to_string();
            assert!(msg.contains(&format!("is `{name}`; use one of")), "{msg}");
        }
    }

    #[test]
    fn a_model_keeps_or_moves_a_picture_the_deck_has_but_adds_no_other() {
        let asset = "a".repeat(64);
        let kept = vec![asset.clone()];
        let pic = |layout: &str, a: &str| json!({"id": "s1", "layout": layout, "title": "T", "image": {"asset": a, "alt": "A warehouse"}});
        let text = json!({"id": "s2", "layout": "section", "title": "Next"});
        let go = |slides: Vec<Value>, kept: &[String]| {
            let mut d = deck();
            d["slides"] = Value::Array(slides);
            check_keeping(d.to_string().as_bytes(), Author::Model, kept)
        };
        // A rewrite that keeps the picture slide (a typo fixed elsewhere).
        assert!(go(vec![pic("image-left", &asset), text.clone()], &kept).is_ok());
        // The same picture moved to another slide, with the other layout.
        assert!(go(vec![text.clone(), pic("image-right", &asset)], &kept).is_ok());
        // A new asset, or any picture when the deck has none, is refused.
        for (slides, kept) in [
            (vec![pic("image-left", &"b".repeat(64))], kept.clone()),
            (vec![pic("image-left", &asset)], Vec::new()),
        ] {
            let e = go(slides, &kept).map(|_| ()).unwrap_err().to_string();
            assert!(e.contains("pictures can't be added from a chat yet"), "{e}");
        }
    }

    #[test]
    fn a_model_cannot_write_a_picture_layout_but_a_person_can() {
        let picture = |layout: &str| json!({"id": "s1", "layout": layout, "title": "T", "image": {"asset": "a".repeat(64), "alt": "A warehouse"}});
        for name in ["image-left", "image-right", "Image Left", "image_right"] {
            let msg = run(&with(picture(name)), Author::Model)
                .map(|_| ())
                .unwrap_err()
                .to_string();
            assert!(
                msg.contains(".layout`") && msg.contains("pictures can't be added from a chat yet"),
                "{name}: {msg}"
            );
            assert!(run(&with(picture(name)), Author::User).is_ok(), "{name}");
        }
    }

    #[test]
    fn a_picture_layout_without_its_picture_is_refused_naming_the_field() {
        for l in ["image-left", "image-right"] {
            let v = with(json!({"id": "s1", "layout": l, "title": "T"}));
            let msg = run(&v, Author::Model).unwrap_err().to_string();
            assert!(
                msg.contains(&format!("a `{l}` slide")) && msg.contains("missing field `image`"),
                "{msg}"
            );
        }
    }

    #[test]
    fn a_content_slide_holds_one_body() {
        let table = json!({"header_rows": 1, "rows": [["a"]]});
        let chart = json!({"type": "bar", "alt": "A", "categories": ["x"], "series": [{"name": "n", "values": [1]}]});
        for s in [
            json!({"id": "s1", "layout": "content", "title": "T"}),
            json!({"id": "s1", "layout": "content", "title": "T", "table": table, "chart": chart}),
            json!({"id": "s1", "layout": "content", "title": "T", "bullets": ["a"], "table": table}),
        ] {
            assert_eq!(
                codes(run(&with(s), Author::User)),
                ["content_needs_one_body"]
            );
        }
    }

    #[test]
    fn style_checks_refuse_a_model_and_warn_a_person() {
        let seven: Vec<String> = (0..7).map(|i| format!("Point {i}")).collect();
        let v = with(json!({"id": "s1", "layout": "content", "title": "T", "bullets": seven}));
        assert_eq!(codes(run(&v, Author::Model)), ["too_many_bullets"]);
        let ok = run(&v, Author::User).unwrap();
        assert_eq!(ok.warnings[0].rule, Rule::TooManyBullets);
        // Beside a chart, five are too many.
        let five: Vec<String> = (0..5).map(|i| format!("Point {i}")).collect();
        let chart = json!({"type": "line", "alt": "A", "categories": ["x"], "series": [{"name": "n", "values": [1]}]});
        let v = with(
            json!({"id": "s1", "layout": "content", "title": "T", "bullets": five, "chart": chart}),
        );
        assert_eq!(codes(run(&v, Author::Model)), ["too_many_bullets"]);
        // Words: 51 in three bullets.
        let long = "word ".repeat(17);
        let v = with(
            json!({"id": "s1", "layout": "content", "title": "T", "bullets": [long, long, long]}),
        );
        assert_eq!(codes(run(&v, Author::Model)), ["too_many_words"]);
        assert_eq!(
            run(&v, Author::User).unwrap().warnings[0].rule,
            Rule::TooManyWords
        );
        // A title-only slide with nothing on it.
        let v = with(json!({"id": "s1", "layout": "title-only"}));
        assert_eq!(codes(run(&v, Author::Model)), ["empty_slide"]);
        assert_eq!(
            run(&v, Author::User).unwrap().warnings[0].rule,
            Rule::EmptySlide
        );
        let v = with(json!({"id": "s1", "layout": "title-only", "notes": "Pause here"}));
        assert!(run(&v, Author::Model).is_ok());
        // Shape and caps are errors for a person too.
        let v = with(
            json!({"id": "s1", "layout": "big-number", "value": "12345678901234567", "label": "L"}),
        );
        assert_eq!(codes(run(&v, Author::User)), ["text_too_long"]);
    }

    #[test]
    fn text_is_plain_and_capped_and_findings_never_repeat_it() {
        let bad_title = format!("{CANARY}\u{202e}");
        let v = with(json!({"id": "s1", "layout": "title", "title": bad_title}));
        let e = run(&v, Author::User).unwrap_err();
        assert_eq!(e.errors[0].rule, Rule::BadText);
        assert_eq!(e.errors[0].path, "slides[0] (s1).title");
        assert!(!e.to_string().contains(CANARY));
        // A line break is fine in notes only.
        let v = with(json!({"id": "s1", "layout": "title", "title": "a\nb"}));
        assert_eq!(codes(run(&v, Author::User)), ["bad_text"]);
        let v = with(json!({"id": "s1", "layout": "title", "title": "T", "notes": "a\n\tb"}));
        assert!(run(&v, Author::User).is_ok());
        let v =
            with(json!({"id": "s1", "layout": "title", "title": "T", "notes": "n".repeat(5_001)}));
        assert_eq!(codes(run(&v, Author::User)), ["text_too_long"]);
        let v = with(json!({"id": "s1", "layout": "quote", "quote": "  "}));
        assert_eq!(codes(run(&v, Author::User)), ["empty_text"]);
        // A joiner inside a word (Persian, emoji) is text, not an override.
        let v = with(json!({"id": "s1", "layout": "title", "title": "می\u{200c}خواهم"}));
        assert!(run(&v, Author::User).is_ok());
    }

    #[test]
    fn lists_columns_and_images_are_checked() {
        let v = with(json!({"id": "s1", "layout": "content", "title": "T", "bullets": []}));
        assert_eq!(codes(run(&v, Author::User)), ["empty_list"]);
        let v = with(
            json!({"id": "s1", "layout": "content", "title": "T", "bullets": [{"text": "a", "sub": ["1", "2", "3", "4"]}]}),
        );
        assert_eq!(codes(run(&v, Author::User)), ["too_many_sub_bullets"]);
        let v = with(json!({"id": "s1", "layout": "comparison", "title": "T",
            "left": {"bullets": ["a"]}, "right": {"heading": "R", "bullets": ["b"]}}));
        assert_eq!(codes(run(&v, Author::User)), ["missing_heading"]);
        let items: Vec<String> = (0..9).map(|i| format!("Item {i}")).collect();
        let v = with(json!({"id": "s1", "layout": "agenda", "title": "T", "items": items}));
        assert_eq!(codes(run(&v, Author::User)), ["too_many_agenda_items"]);
        let v = with(
            json!({"id": "s1", "layout": "image-left", "title": "T", "image": {"asset": "A".repeat(64), "alt": "x"}}),
        );
        assert_eq!(codes(run(&v, Author::User)), ["bad_asset"]);
        let v = with(
            json!({"id": "s1", "layout": "image-left", "title": "T", "image": {"asset": "a".repeat(64), "alt": ""}}),
        );
        assert_eq!(codes(run(&v, Author::User)), ["empty_text"]);
    }

    #[test]
    fn tables_are_checked() {
        let t = |table: Value| {
            with(json!({"id": "s1", "layout": "content", "title": "T", "table": table}))
        };
        for bad in [
            json!({"header_rows": 2, "rows": [["a"], ["b"], ["c"]]}),
            json!({"header_rows": 1, "rows": []}),
            json!({"header_rows": 1, "rows": [[]]}),
            json!({"header_rows": 1, "rows": [["a", "b"], ["c"]]}),
        ] {
            assert_eq!(
                codes(run(&t(bad.clone()), Author::User)),
                ["bad_table"],
                "{bad}"
            );
        }
        let nine = vec![vec!["x"]; 9];
        assert_eq!(
            codes(run(
                &t(json!({"header_rows": 1, "rows": nine})),
                Author::User
            )),
            ["table_too_large"]
        );
        let wide = vec![vec!["x"; 7]];
        assert_eq!(
            codes(run(
                &t(json!({"header_rows": 0, "rows": wide})),
                Author::User
            )),
            ["table_too_large"]
        );
    }

    #[test]
    fn charts_are_checked() {
        let c = |chart: Value| {
            with(json!({"id": "s1", "layout": "content", "title": "T", "chart": chart}))
        };
        let s = |values: Value| json!([{"name": "n", "values": values}]);
        for (bad, code) in [
            (
                json!({"type": "bar", "alt": "A", "series": s(json!([1]))}),
                "bad_chart",
            ),
            (
                json!({"type": "bar", "alt": "A", "categories": ["x", "y"], "series": s(json!([1]))}),
                "bad_chart",
            ),
            (
                json!({"type": "bar", "alt": "A", "categories": ["x"], "series": []}),
                "bad_chart",
            ),
            (
                json!({"type": "line", "alt": "A", "categories": ["x"], "series": [{"name": "n", "points": [[1, 2]]}]}),
                "bad_chart",
            ),
            (
                json!({"type": "pie", "alt": "A", "categories": ["x"], "series": [{"name": "a", "values": [1]}, {"name": "b", "values": [1]}]}),
                "bad_chart",
            ),
            (
                json!({"type": "pie", "alt": "A", "categories": ["x"], "series": s(json!([-1]))}),
                "bad_number",
            ),
            (
                json!({"type": "pie", "alt": "A", "categories": ["x", "y"], "series": s(json!([0, 0]))}),
                "bad_number",
            ),
            (
                json!({"type": "scatter", "alt": "A", "categories": ["x"], "series": [{"name": "n", "points": [[1, 2]]}]}),
                "bad_chart",
            ),
            (
                json!({"type": "scatter", "alt": "A", "series": [{"name": "n", "points": []}]}),
                "bad_chart",
            ),
            (
                json!({"type": "bar", "alt": "", "categories": ["x"], "series": s(json!([1]))}),
                "empty_text",
            ),
        ] {
            assert_eq!(codes(run(&c(bad.clone()), Author::User)), [code], "{bad}");
        }
        let cats: Vec<String> = (0..25).map(|i| format!("c{i}")).collect();
        let vals = vec![1; 25];
        assert_eq!(
            codes(run(
                &c(
                    json!({"type": "bar", "alt": "A", "categories": cats, "series": s(json!(vals))})
                ),
                Author::User
            )),
            ["chart_too_large"]
        );
        let seven: Vec<Value> = (0..7)
            .map(|i| json!({"name": format!("s{i}"), "values": [1]}))
            .collect();
        assert_eq!(
            codes(run(
                &c(json!({"type": "bar", "alt": "A", "categories": ["x"], "series": seven})),
                Author::User
            )),
            ["chart_too_large"]
        );
        // A chart's alt text is required by the shape.
        let e = run(
            &c(json!({"type": "bar", "categories": ["x"], "series": s(json!([1]))})),
            Author::User,
        )
        .unwrap_err();
        assert_eq!(e.errors[0].rule, Rule::WrongShape);
        assert!(e.to_string().contains("`alt`"), "{e}");
    }
}
