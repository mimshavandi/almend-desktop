//! The Docs model (ADR-0024 Amendment A, A.2): a closed JSON schema, `almend.doc/1`, and the
//! validator the host runs on every Docs version before it is stored, whoever wrote it.
//!
//! Node and mark names follow ProseMirror and Tiptap (`heading`, `paragraph`, `bullet`-style
//! lists, `bold`, `italic`, `code`, `link`) so a mapping stays cheap, but the shape is ours and
//! nothing here depends on either.
//!
//! The validator parses data, never code. It refuses unknown fields, caps every size, and its
//! findings are typed rules with paths made of field names and indices: **they never repeat any
//! document text**, because a tool result must not carry text into a chat (ADR-0022 §4).

use dn_core::artifact::Author;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

/// The schema name and version this build writes and reads.
pub const SCHEMA: &str = "almend.doc/1";
/// Largest document JSON (bytes).
pub const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
/// Most blocks in a document, nested ones included.
pub const MAX_BLOCKS: usize = 5_000;
/// Deepest nesting of blocks (a top-level block is depth 1).
pub const MAX_DEPTH: usize = 6;
/// Deepest nesting of lists in lists.
pub const MAX_LIST_DEPTH: usize = 3;
/// Most rows and columns in a table.
pub const MAX_TABLE_ROWS: usize = 200;
pub const MAX_TABLE_COLUMNS: usize = 30;
/// Most characters in one text field.
pub const MAX_TEXT_CHARS: usize = 100_000;
/// Most image blocks in a document (the per-artifact asset caps are enforced by the asset store).
pub const MAX_IMAGES: usize = 100;
/// Most sources a document may cite.
pub const MAX_SOURCES: usize = 200;
/// Most marks on one run of text.
pub const MAX_MARKS: usize = 8;
/// Longest title, language tag, link address and alt text (characters).
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_LANG_CHARS: usize = 35;
pub const MAX_HREF_CHARS: usize = 2_048;
pub const MAX_ALT_CHARS: usize = 1_000;
/// Most nodes in all: blocks, list items, table cells and runs of text together.
pub const MAX_NODES: usize = 50_000;
/// Findings listed in one refusal.
pub const MAX_FINDINGS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Doc {
    pub schema: String,
    pub lang: String,
    pub title: String,
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

// `Doc` and `Source` are read from a JSON object only: serde would also accept a plain struct as
// an array of its fields, a second spelling of the same data that nothing should have to handle.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocWire {
    schema: String,
    lang: String,
    title: String,
    blocks: Vec<Block>,
    #[serde(default)]
    sources: Vec<Source>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceWire {
    id: String,
    title: String,
    #[serde(default)]
    url: Option<String>,
}

struct MapOnly<T>(std::marker::PhantomData<T>);

impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for MapOnly<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<T, A::Error> {
        T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
    }
}

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = d.deserialize_map(MapOnly::<DocWire>(std::marker::PhantomData))?;
        Ok(Doc {
            schema: w.schema,
            lang: w.lang,
            title: w.title,
            blocks: w.blocks,
            sources: w.sources,
        })
    }
}

impl<'de> Deserialize<'de> for Source {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = d.deserialize_map(MapOnly::<SourceWire>(std::marker::PhantomData))?;
        Ok(Source {
            id: w.id,
            title: w.title,
            url: w.url,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    Heading {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        level: u8,
        content: Vec<Inline>,
    },
    Paragraph {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        content: Vec<Inline>,
    },
    List {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default)]
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Table {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        header_rows: u8,
        columns: u8,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Image {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The image's content hash (64 lowercase hex characters, SHA-256).
        asset: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
        #[serde(default)]
        decorative: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        caption: Option<Vec<Inline>>,
    },
    Quote {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        content: Vec<Block>,
    },
    Code {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
        text: String,
    },
    Callout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        kind: CalloutKind,
        content: Vec<Block>,
    },
    Divider {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    PageBreak {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalloutKind {
    Info,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Inline {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        marks: Vec<Mark>,
    },
    /// A citation: points at a `sources` entry by id.
    Citation { source: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mark {
    Bold,
    Italic,
    Code,
    Link { href: String },
}

impl Block {
    fn id_mut(&mut self) -> &mut Option<String> {
        match self {
            Block::Heading { id, .. }
            | Block::Paragraph { id, .. }
            | Block::List { id, .. }
            | Block::Table { id, .. }
            | Block::Image { id, .. }
            | Block::Quote { id, .. }
            | Block::Code { id, .. }
            | Block::Callout { id, .. }
            | Block::Divider { id }
            | Block::PageBreak { id } => id,
        }
    }

    fn id(&self) -> Option<&str> {
        match self {
            Block::Heading { id, .. }
            | Block::Paragraph { id, .. }
            | Block::List { id, .. }
            | Block::Table { id, .. }
            | Block::Image { id, .. }
            | Block::Quote { id, .. }
            | Block::Code { id, .. }
            | Block::Callout { id, .. }
            | Block::Divider { id }
            | Block::PageBreak { id } => id.as_deref(),
        }
    }

    fn children_mut(&mut self) -> Vec<&mut Vec<Block>> {
        match self {
            Block::List { items, .. } => items.iter_mut().collect(),
            Block::Quote { content, .. } | Block::Callout { content, .. } => vec![content],
            _ => Vec::new(),
        }
    }
}

/// Why a document is refused or flagged. Each rule has fixed words; none quotes the document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rule {
    TooLarge,
    NotJson,
    WrongShape,
    NewerSchema,
    UnknownSchema,
    BadLang,
    BadTitle,
    BadId,
    DuplicateId,
    TooManyBlocks,
    TooDeep,
    ListsTooDeep,
    TextTooLong,
    BadLevel,
    HeadingSkipsLevel,
    TooManyMarks,
    BadLink,
    UnknownSource,
    TooManySources,
    BadTable,
    TableTooLarge,
    NoHeaderRow,
    BadAsset,
    TooManyImages,
    NeedsAltOrDecorative,
    AltTooLong,
    LinkTextIsAnAddress,
    BadText,
    BadCodeLanguage,
    TooManyNodes,
    EmptyList,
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
            Rule::BadTitle => "bad_title",
            Rule::BadId => "bad_id",
            Rule::DuplicateId => "duplicate_id",
            Rule::TooManyBlocks => "too_many_blocks",
            Rule::TooDeep => "too_deep",
            Rule::ListsTooDeep => "lists_too_deep",
            Rule::TextTooLong => "text_too_long",
            Rule::BadLevel => "bad_level",
            Rule::HeadingSkipsLevel => "heading_skips_level",
            Rule::TooManyMarks => "too_many_marks",
            Rule::BadLink => "bad_link",
            Rule::UnknownSource => "unknown_source",
            Rule::TooManySources => "too_many_sources",
            Rule::BadTable => "bad_table",
            Rule::TableTooLarge => "table_too_large",
            Rule::NoHeaderRow => "no_header_row",
            Rule::BadAsset => "bad_asset",
            Rule::TooManyImages => "too_many_images",
            Rule::NeedsAltOrDecorative => "needs_alt_or_decorative",
            Rule::AltTooLong => "alt_too_long",
            Rule::LinkTextIsAnAddress => "link_text_is_an_address",
            Rule::BadText => "bad_text",
            Rule::BadCodeLanguage => "bad_code_language",
            Rule::TooManyNodes => "too_many_nodes",
            Rule::EmptyList => "empty_list",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Rule::TooLarge => "the document is over 2 MB",
            Rule::NotJson => "the document is not valid JSON, or is nested too deeply",
            Rule::WrongShape => {
                "doesn't match the Docs schema (a missing, unknown or mistyped field; see artifact_guide(\"artifact-doc\"))"
            }
            Rule::NewerSchema => "this was made with a newer version of Almend",
            Rule::UnknownSchema => "the schema must be \"almend.doc/1\"",
            Rule::BadLang => "lang must be a language tag such as \"en\" or \"pt-BR\"",
            Rule::BadTitle => "the title must be 1 to 200 characters",
            Rule::BadId => "ids are 1 to 16 characters from a-z and 0-9",
            Rule::DuplicateId => "this id is used more than once",
            Rule::TooManyBlocks => "a document holds at most 5,000 blocks",
            Rule::TooDeep => "blocks nest at most 6 deep",
            Rule::ListsTooDeep => "lists nest at most 3 deep",
            Rule::TextTooLong => "a text field holds at most 100,000 characters",
            Rule::BadLevel => "headings are 1 to 4",
            Rule::HeadingSkipsLevel => {
                "a heading may not skip a level (start at 1, then go one deeper at a time)"
            }
            Rule::TooManyMarks => "a run of text has at most 8 marks",
            Rule::BadLink => "links are https, http or mailto addresses without spaces",
            Rule::UnknownSource => "this citation names a source that isn't in sources",
            Rule::TooManySources => "a document cites at most 200 sources",
            Rule::BadTable => {
                "every row must have exactly `columns` cells, and header_rows can't exceed the rows"
            }
            Rule::TableTooLarge => "a table has at most 200 rows and 30 columns",
            Rule::NoHeaderRow => "a table needs a header row (header_rows of at least 1)",
            Rule::BadAsset => {
                "an image's asset is the image's 64-character SHA-256 hash in lower case"
            }
            Rule::TooManyImages => "a document holds at most 100 images",
            Rule::NeedsAltOrDecorative => "an image needs alt text, or decorative: true",
            Rule::AltTooLong => "alt text is at most 1,000 characters",
            Rule::LinkTextIsAnAddress => {
                "link text should say where the link goes, not be the address"
            }
            Rule::BadText => "text can't hold control characters or invisible direction overrides",
            Rule::BadCodeLanguage => {
                "a code language is 1 to 32 characters from a-z, 0-9 and + # . _ -"
            }
            Rule::TooManyNodes => {
                "a document holds at most 50,000 items, cells and runs of text in all"
            }
            Rule::EmptyList => "a list needs items, and each item needs at least one block",
        }
    }
}

/// One finding: where, and which rule. The path is made of field names and indices only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub path: String,
    pub rule: Rule,
    /// For a wrong shape: which field or type, taken from the parser's message with every
    /// quoted value left out (see [`shape_hint`]). `None` for every other rule.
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

/// A document the host accepts: ids assigned, plus the warnings that didn't stop it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub doc: Doc,
    pub warnings: Vec<Finding>,
}

impl Checked {
    /// The hash of every image the document names, in order.
    pub fn assets(&self) -> Vec<&str> {
        fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
            for b in blocks {
                match b {
                    Block::Image { asset, .. } => out.push(asset),
                    Block::List { items, .. } => items.iter().for_each(|i| walk(i, out)),
                    Block::Quote { content, .. } | Block::Callout { content, .. } => {
                        walk(content, out)
                    }
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.doc.blocks, &mut out);
        out
    }

    /// The canonical JSON that is stored.
    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.doc).expect("a Doc always serialises")
    }
}

/// A refusal: up to [`MAX_FINDINGS`] errors (more are dropped), no document text.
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

/// Parse and check a Docs document. Accessibility rules (a heading never skips a level, an
/// image has alt text or is decorative, a table has a header row) are errors for a model's write
/// and warnings for a person's, so a person can always save (A.2).
pub fn check(bytes: &[u8], author: Author) -> Result<Checked, Refused> {
    let refuse = |path: &str, rule| Refused {
        errors: vec![Finding {
            path: path.to_owned(),
            rule,
            hint: None,
        }],
    };
    if bytes.len() > MAX_JSON_BYTES {
        return Err(refuse("", Rule::TooLarge));
    }
    // serde_json refuses nesting past 128, so the parse can't overflow the stack. Its error text
    // can quote document text (a field name, a value), so it is never shown.
    let mut doc: Doc = match serde_json::from_slice(bytes) {
        Ok(d) => d,
        Err(e) if e.is_syntax() || e.is_eof() => return Err(refuse("", Rule::NotJson)),
        Err(e) => return Err(wrong_shape(bytes, &e)),
    };
    let mut cx = Cx::new(author);
    cx.doc_fields(&doc);
    if cx.errors.is_empty() {
        cx.blocks(&doc.blocks, "blocks", 1, 0);
    }
    if !cx.errors.is_empty() {
        return Err(Refused { errors: cx.errors });
    }
    assign_ids(&mut doc.blocks, &cx.ids);
    Ok(Checked {
        doc,
        warnings: cx.warnings,
    })
}

/// What a shape error says about the document, without its text. serde's message can quote a
/// value (`invalid type: string "…"`) or the document's own field names, so only the host's
/// words are kept: a missing field, that a field or type is unknown with the names the host
/// expects, and what type was expected. Anything else yields no hint.
pub(crate) fn shape_hint(msg: &str) -> Option<String> {
    // serde appends " at line N column M"; take it off only when that is what the end says.
    let msg = match msg.rfind(" at line ") {
        Some(i)
            if msg[i + " at line ".len()..]
                .chars()
                .all(|c| c.is_ascii_digit() || " column".contains(c)) =>
        {
            &msg[..i]
        }
        _ => msg,
    };
    // The host's names are in backticks; a name that isn't plain is dropped.
    let names = |s: &str| -> Vec<String> {
        s.split('`')
            .skip(1)
            .step_by(2)
            .filter(|n| {
                !n.is_empty()
                    && n.len() <= 40
                    && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .map(|n| format!("`{n}`"))
            .collect()
    };
    // Everything the document wrote comes before serde's last ", expected ", and what follows
    // it is the host's own words, so the tail is read from the last marker.
    let expected = msg.rsplit_once(", expected ").map(|(_, e)| e);
    if let Some(rest) = msg.strip_prefix("missing field ") {
        let n = names(rest);
        return Some(format!("missing field {}", n.first()?));
    }
    let kind = if msg.starts_with("unknown field ") {
        Some("field")
    } else if msg.starts_with("unknown variant ") {
        Some("type")
    } else {
        None
    };
    if let (Some(kind), Some(expected)) = (kind, expected) {
        let list = names(expected);
        if list.is_empty() {
            return None;
        }
        // The unknown name is the document's own text, so it is not repeated.
        return Some(format!(
            "an unknown {kind}; expected one of {}",
            list.join(", ")
        ));
    }
    if msg.starts_with("invalid type") || msg.starts_with("invalid value") {
        let e: String = expected?
            .chars()
            .take(60)
            .filter(|c| c.is_ascii_alphanumeric() || " _-".contains(*c))
            .collect();
        return Some(format!("expected {}", e.trim()));
    }
    None
}

/// The finding for a document the parser refused: the first block that doesn't parse (by its
/// place in `blocks` and its type, when that is one of ours) with the parser's hint, or the
/// hint for the whole document when the fault isn't in a block.
fn wrong_shape(bytes: &[u8], whole: &serde_json::Error) -> Refused {
    const TYPES: [&str; 9] = [
        "heading",
        "paragraph",
        "list",
        "table",
        "quote",
        "code",
        "callout",
        "divider",
        "page_break",
    ];
    let mut path = String::new();
    let mut hint = shape_hint(&whole.to_string());
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(bytes)
        && let Some(blocks) = v.get("blocks").and_then(|b| b.as_array())
        && let Some((i, e)) = blocks.iter().enumerate().find_map(|(i, b)| {
            serde_json::from_value::<Block>(b.clone())
                .err()
                .map(|e| (i, e))
        })
    {
        path = format!("blocks[{i}]");
        hint = shape_hint(&e.to_string());
        let ty = blocks[i].get("type").and_then(|t| t.as_str());
        if let Some(t) = ty.filter(|t| TYPES.contains(t)) {
            hint = Some(match hint {
                Some(h) => format!("a `{t}` block: {h}"),
                None => format!("a `{t}` block"),
            });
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

struct Cx {
    author: Author,
    errors: Vec<Finding>,
    warnings: Vec<Finding>,
    blocks: usize,
    nodes: usize,
    images: usize,
    ids: HashSet<String>,
    sources: HashSet<String>,
    last_heading: u8,
    stop: bool,
}

impl Cx {
    fn new(author: Author) -> Self {
        Cx {
            author,
            errors: Vec::new(),
            warnings: Vec::new(),
            blocks: 0,
            nodes: 0,
            images: 0,
            ids: HashSet::new(),
            sources: HashSet::new(),
            last_heading: 0,
            stop: false,
        }
    }

    fn err(&mut self, path: &str, rule: Rule) {
        if self.errors.len() < MAX_FINDINGS {
            self.errors.push(Finding {
                hint: None,
                path: path.to_owned(),
                rule,
            });
        }
        if self.errors.len() >= MAX_FINDINGS {
            self.stop = true;
        }
    }

    /// An accessibility rule: an error for a model, a warning otherwise.
    fn a11y(&mut self, path: &str, rule: Rule) {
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

    fn doc_fields(&mut self, doc: &Doc) {
        if doc.schema != SCHEMA {
            let newer = doc
                .schema
                .strip_prefix("almend.doc/")
                .and_then(|n| n.parse::<u32>().ok())
                .is_some_and(|n| n > 1);
            self.err(
                "schema",
                if newer {
                    Rule::NewerSchema
                } else {
                    Rule::UnknownSchema
                },
            );
            return;
        }
        if !valid_lang(&doc.lang) {
            self.err("lang", Rule::BadLang);
        }
        self.plain(&doc.title, "title", MAX_TITLE_CHARS, Rule::BadTitle);
        if doc.sources.len() > MAX_SOURCES {
            self.err("sources", Rule::TooManySources);
            return;
        }
        for (i, s) in doc.sources.iter().enumerate() {
            let p = format!("sources[{i}]");
            if !valid_id(&s.id) {
                self.err(&format!("{p}.id"), Rule::BadId);
            } else if !self.sources.insert(s.id.clone()) || !self.ids.insert(s.id.clone()) {
                // Source ids and block ids share one namespace, so no two anchors collide.
                self.err(&format!("{p}.id"), Rule::DuplicateId);
            }
            self.plain(
                &s.title,
                &format!("{p}.title"),
                MAX_TITLE_CHARS,
                Rule::BadTitle,
            );
            if let Some(u) = &s.url
                && !valid_href(u, false)
            {
                self.err(&format!("{p}.url"), Rule::BadLink);
            }
        }
    }

    /// Body text and code: capped, no control characters (a tab and a line break are fine) and no
    /// invisible direction overrides ("Trojan Source").
    fn text_len(&mut self, s: &str, path: &str) {
        if s.len() > MAX_TEXT_CHARS * 4 || s.chars().count() > MAX_TEXT_CHARS {
            self.err(path, Rule::TextTooLong);
        } else if s
            .chars()
            .any(|c| (c.is_control() && c != '\n' && c != '\t') || is_override_char(c))
        {
            self.err(path, Rule::BadText);
        }
    }

    /// A one-line label (title, alt text, a source's title): not empty, within `max` characters,
    /// no control or invisible characters at all.
    fn plain(&mut self, s: &str, path: &str, max: usize, too_long: Rule) {
        if s.trim().is_empty() || s.chars().count() > max {
            self.err(path, too_long);
        } else if s.chars().any(|c| c.is_control() || is_format_char(c)) {
            self.err(path, Rule::BadText);
        }
    }

    /// One more list item, table cell or run of text.
    fn node(&mut self, path: &str) {
        self.nodes += 1;
        if self.nodes == MAX_NODES + 1 {
            self.err(path, Rule::TooManyNodes);
            self.stop = true;
        }
    }

    fn blocks(&mut self, blocks: &[Block], path: &str, depth: usize, lists: usize) {
        if depth > MAX_DEPTH {
            self.err(path, Rule::TooDeep);
            return;
        }
        for (i, b) in blocks.iter().enumerate() {
            if self.stop {
                return;
            }
            let p = format!("{path}[{i}]");
            self.blocks += 1;
            self.node(&p);
            if self.blocks > MAX_BLOCKS {
                self.err(&p, Rule::TooManyBlocks);
                self.stop = true;
                return;
            }
            if let Some(id) = b.id() {
                if !valid_id(id) {
                    self.err(&format!("{p}.id"), Rule::BadId);
                } else if !self.ids.insert(id.to_owned()) {
                    self.err(&format!("{p}.id"), Rule::DuplicateId);
                }
            }
            self.block(b, &p, depth, lists);
        }
    }

    fn block(&mut self, b: &Block, p: &str, depth: usize, lists: usize) {
        match b {
            Block::Heading { level, content, .. } => {
                if !(1..=4).contains(level) {
                    self.err(&format!("{p}.level"), Rule::BadLevel);
                } else {
                    if *level > self.last_heading + 1 {
                        self.a11y(&format!("{p}.level"), Rule::HeadingSkipsLevel);
                    }
                    self.last_heading = *level;
                }
                self.inlines(content, &format!("{p}.content"));
            }
            Block::Paragraph { content, .. } => self.inlines(content, &format!("{p}.content")),
            Block::List { items, .. } => {
                if lists + 1 > MAX_LIST_DEPTH {
                    self.err(p, Rule::ListsTooDeep);
                    return;
                }
                if items.is_empty() {
                    self.err(p, Rule::EmptyList);
                }
                for (i, item) in items.iter().enumerate() {
                    if self.stop {
                        return;
                    }
                    self.node(&format!("{p}.items[{i}]"));
                    if item.is_empty() {
                        self.err(&format!("{p}.items[{i}]"), Rule::EmptyList);
                        continue;
                    }
                    self.blocks(item, &format!("{p}.items[{i}]"), depth + 1, lists + 1);
                }
            }
            Block::Table {
                header_rows,
                columns,
                rows,
                ..
            } => self.table(*header_rows, *columns, rows, p),
            Block::Image {
                asset,
                alt,
                decorative,
                caption,
                ..
            } => {
                self.images += 1;
                if self.images == MAX_IMAGES + 1 {
                    self.err(p, Rule::TooManyImages);
                }
                if !valid_asset(asset) {
                    self.err(&format!("{p}.asset"), Rule::BadAsset);
                }
                match alt {
                    Some(a) if a.chars().count() > MAX_ALT_CHARS => {
                        self.err(&format!("{p}.alt"), Rule::AltTooLong)
                    }
                    Some(a) if !a.trim().is_empty() => {
                        self.plain(a, &format!("{p}.alt"), MAX_ALT_CHARS, Rule::AltTooLong)
                    }
                    _ if *decorative => {}
                    _ => self.a11y(p, Rule::NeedsAltOrDecorative),
                }
                if let Some(c) = caption {
                    self.inlines(c, &format!("{p}.caption"));
                }
            }
            Block::Quote { content, .. } | Block::Callout { content, .. } => {
                self.blocks(content, &format!("{p}.content"), depth + 1, lists)
            }
            Block::Code { language, text, .. } => {
                self.text_len(text, &format!("{p}.text"));
                if language.as_deref().is_some_and(|l| !valid_code_language(l)) {
                    self.err(&format!("{p}.language"), Rule::BadCodeLanguage);
                }
            }
            Block::Divider { .. } | Block::PageBreak { .. } => {}
        }
    }

    fn table(&mut self, header_rows: u8, columns: u8, rows: &[Vec<Vec<Inline>>], p: &str) {
        if rows.len() > MAX_TABLE_ROWS || usize::from(columns) > MAX_TABLE_COLUMNS {
            self.err(p, Rule::TableTooLarge);
            return;
        }
        if columns == 0
            || rows.is_empty()
            || usize::from(header_rows) > rows.len()
            || rows.iter().any(|r| r.len() != usize::from(columns))
        {
            self.err(p, Rule::BadTable);
            return;
        }
        if header_rows == 0 {
            self.a11y(&format!("{p}.header_rows"), Rule::NoHeaderRow);
        }
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if self.stop {
                    return;
                }
                self.node(&format!("{p}.rows[{r}][{c}]"));
                self.inlines(cell, &format!("{p}.rows[{r}][{c}]"));
            }
        }
    }

    fn inlines(&mut self, runs: &[Inline], path: &str) {
        for (i, run) in runs.iter().enumerate() {
            if self.stop {
                return;
            }
            let p = format!("{path}[{i}]");
            self.node(&p);
            match run {
                Inline::Text { text, marks } => {
                    self.text_len(text, &format!("{p}.text"));
                    if marks.len() > MAX_MARKS {
                        self.err(&format!("{p}.marks"), Rule::TooManyMarks);
                        continue;
                    }
                    for (m, mark) in marks.iter().enumerate() {
                        if let Mark::Link { href } = mark {
                            if !valid_href(href, true) {
                                self.err(&format!("{p}.marks[{m}].href"), Rule::BadLink);
                            } else if looks_like_address(text) || vague_link_text(text) {
                                // Always a warning (A.3), even for a model.
                                if self.warnings.len() < MAX_FINDINGS {
                                    self.warnings.push(Finding {
                                        path: format!("{p}.text"),
                                        rule: Rule::LinkTextIsAnAddress,
                                        hint: None,
                                    });
                                }
                            }
                        }
                    }
                }
                Inline::Citation { source } => {
                    if !self.sources.contains(source) {
                        self.err(&format!("{p}.source"), Rule::UnknownSource);
                    }
                }
            }
        }
    }
}

fn valid_id(s: &str) -> bool {
    (1..=16).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

pub(crate) fn valid_asset(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A BCP 47-style tag: a 2 or 3 letter language, then up to three subtags of 2 to 8 letters or
/// digits.
pub(crate) fn valid_lang(s: &str) -> bool {
    if s.is_empty() || s.len() > MAX_LANG_CHARS {
        return false;
    }
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or("");
    if !(2..=3).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    let rest: Vec<&str> = parts.collect();
    rest.len() <= 3
        && rest
            .iter()
            .all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// `https`, `http` or (when `mail`) `mailto` only, in plain ASCII: the characters RFC 3986 allows
/// in an address, minus the quote `'`, so no exporter has to escape anything to be safe. A
/// non-ASCII host must be written in punycode, so a look-alike letter can't pass for a Latin one.
fn valid_href(s: &str, mail: bool) -> bool {
    if s.is_empty() || s.len() > MAX_HREF_CHARS || !s.bytes().all(href_byte) {
        return false;
    }
    // A `%` is followed by two hex digits.
    let b = s.as_bytes();
    if b.iter().enumerate().any(|(i, &c)| {
        c == b'%'
            && !(i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit())
    }) {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(rest) = lower.strip_prefix(scheme) {
            let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
            // A host starts the authority; user information (`trusted.com@evil.com`) is refused.
            return authority
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphanumeric())
                && !authority.contains('@');
        }
    }
    mail && lower.strip_prefix("mailto:").is_some_and(valid_mailto)
}

fn href_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&()*+,;=%".contains(&b)
}

/// `mailto:` takes addresses, and `subject` and `body` only: no extra recipients by header and no
/// encoded line breaks.
fn valid_mailto(rest: &str) -> bool {
    let (to, query) = rest.split_once('?').unwrap_or((rest, ""));
    let q = query.to_ascii_lowercase();
    // One recipient: a comma or semicolon (Outlook's separator) would name several.
    !to.is_empty()
        && !to.contains([',', ';'])
        && !to.to_ascii_lowercase().contains("%2c")
        && !to.to_ascii_lowercase().contains("%3b")
        && !rest.to_ascii_lowercase().contains("%0d")
        && !rest.to_ascii_lowercase().contains("%0a")
        && q.split('&')
            .filter(|kv| !kv.is_empty())
            .all(|kv| matches!(kv.split('=').next(), Some("subject" | "body")))
}

fn valid_code_language(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+#._-".contains(&b))
}

/// Direction overrides and isolates: they reorder how text reads.
pub(crate) fn is_override_char(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Invisible characters (the Unicode "format" characters that matter here): zero-width and
/// direction marks, word joiners, tag characters.
pub(crate) fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
        | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

fn looks_like_address(text: &str) -> bool {
    let t = text.trim().to_ascii_lowercase();
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("www.")
}

fn vague_link_text(text: &str) -> bool {
    matches!(
        text.trim().to_ascii_lowercase().as_str(),
        "click here" | "here" | "link" | "this link" | "read more"
    )
}

/// Gives every block without an id one: `b1`, `b2`, … skipping any id already in use. Runs only on
/// a document that passed the checks, so its depth is bounded.
fn assign_ids(blocks: &mut [Block], used: &HashSet<String>) {
    fn walk(blocks: &mut [Block], used: &HashSet<String>, next: &mut u32) {
        for b in blocks {
            if b.id_mut().is_none() {
                loop {
                    *next += 1;
                    let id = format!("b{next}");
                    if !used.contains(&id) {
                        *b.id_mut() = Some(id);
                        break;
                    }
                }
            }
            for child in b.children_mut() {
                walk(child, used, next);
            }
        }
    }
    let mut next = 0;
    walk(blocks, used, &mut next);
}

#[cfg(test)]
mod shape_hint_tests {
    use super::*;

    #[test]
    fn a_wrong_shape_names_the_field_and_never_quotes_the_text() {
        // The ways a model got a document wrong (Qwen3 32B, a project brief and a meal plan).
        for (doc, want) in [
            (
                r#"{"schema":"almend.doc/1","lang":"en","blocks":[]}"#,
                "missing field `title`",
            ),
            (
                r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[],"metadata":{"note":"SECRET-TEXT"}}"#,
                "an unknown field; expected one of `schema`",
            ),
            (
                r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[{"type":"table","header_rows":1,"columns":1,"rows":[[["SECRET-TEXT"]]]}]}"#,
                "a `table` block: expected internally tagged enum Inline",
            ),
        ] {
            let e = check(doc.as_bytes(), Author::Model)
                .unwrap_err()
                .to_string();
            assert!(e.contains(want), "{e}");
            assert!(!e.contains("SECRET-TEXT"), "{e}");
        }
    }

    #[test]
    fn a_value_or_name_that_looks_like_serdes_own_words_is_never_repeated() {
        // ", expected " and backticks inside a value and inside a field name.
        for doc in [
            r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[{"type":"table","header_rows":1,"columns":1,"rows":"foo, expected `SECRET` or `LEAK`"}]}"#,
            r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[],"x, expected `SECRET` at line 9":1}"#,
            r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[{"type":"heading","level":1,"content":[],"a`SECRET`, expected `LEAK`":1}]}"#,
            r#"{"schema":"almend.doc/1","lang":"en","title":"T","blocks":[{"type":"foo, expected `SECRET`"}]}"#,
        ] {
            let e = check(doc.as_bytes(), Author::Model)
                .unwrap_err()
                .to_string();
            assert!(!e.contains("SECRET") && !e.contains("LEAK"), "{e}");
        }
        // Both names of serde's "expected `a` or `b`" are kept.
        assert_eq!(
            shape_hint("unknown field `zz, expected `q``, expected `a` or `b`").as_deref(),
            Some("an unknown field; expected one of `a`, `b`")
        );
        assert_eq!(
            shape_hint(
                "invalid type: string \"x, expected y\", expected a sequence at line 1 column 9"
            )
            .as_deref(),
            Some("expected a sequence")
        );
    }

    #[test]
    fn the_block_that_is_wrong_is_named_by_its_place_and_type() {
        // Qwen3 32B's meal plan, twice in three tries: a table whose cells are `{"text":…}`
        // objects instead of lists of runs, after a good heading.
        let doc = r#"{"schema":"almend.doc/1","lang":"en","title":"Weekly Meal Plan","blocks":[
            {"type":"heading","level":1,"content":[{"type":"text","text":"Weekly Meal Plan"}]},
            {"type":"table","header_rows":1,"columns":2,"rows":[[{"text":"Day"},{"text":"Dinner"}],[{"text":"Monday"},{"text":"Pasta"}]]}]}"#;
        let e = check(doc.as_bytes(), Author::Model)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("`blocks[1]`") && e.contains("a `table` block"),
            "{e}"
        );
        assert!(!e.contains("Pasta"), "{e}");
        // A list that gives `items` on a heading, as the project brief did.
        let doc = r#"{"schema":"almend.doc/1","lang":"en","title":"B","blocks":[
            {"type":"heading","level":1,"content":[{"type":"text","text":"B"}],"items":[]}]}"#;
        let e = check(doc.as_bytes(), Author::Model)
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("an unknown field") && e.contains("`level`") && e.contains("`blocks[0]`"),
            "{e}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const CANARY: &str = "ZQXcanaryZQX";

    fn doc(blocks: Value) -> Value {
        json!({"schema": SCHEMA, "lang": "en", "title": "T", "blocks": blocks})
    }

    fn run(v: &Value, who: Author) -> Result<Checked, Refused> {
        check(v.to_string().as_bytes(), who)
    }

    fn codes(r: Result<Checked, Refused>) -> Vec<&'static str> {
        match r {
            Ok(_) => vec![],
            Err(e) => e.errors.iter().map(|f| f.rule.code()).collect(),
        }
    }

    fn p(text: &str) -> Value {
        json!({"type": "paragraph", "content": [{"type": "text", "text": text}]})
    }

    #[test]
    fn a_small_document_is_accepted_and_gets_ids() {
        let v = doc(json!([
            {"type": "heading", "level": 1, "content": [{"type": "text", "text": "Hi"}]},
            p("Body"),
            {"type": "list", "ordered": true, "items": [[p("a")], [p("b")]]},
        ]));
        let ok = run(&v, Author::Model).unwrap();
        let mut ids = HashSet::new();
        fn collect(b: &[Block], ids: &mut HashSet<String>) {
            for b in b {
                assert!(ids.insert(b.id().expect("assigned").to_owned()));
                if let Block::List { items, .. } = b {
                    for i in items {
                        collect(i, ids);
                    }
                }
            }
        }
        collect(&ok.doc.blocks, &mut ids);
        assert_eq!(ids.len(), 5);
        // Canonical JSON checks again to the same document (ids kept).
        assert_eq!(
            check(ok.to_json().as_bytes(), Author::Model).unwrap().doc,
            ok.doc
        );
    }

    #[test]
    fn assigned_ids_skip_ones_in_use() {
        let v = doc(json!([
            {"type": "paragraph", "id": "b1", "content": []},
            {"type": "paragraph", "content": []},
        ]));
        let ok = run(&v, Author::User).unwrap();
        assert_eq!(ok.doc.blocks[0].id(), Some("b1"));
        assert_eq!(ok.doc.blocks[1].id(), Some("b2"));
    }

    #[test]
    fn ids_are_constrained_and_unique() {
        for bad in ["__proto__", "", "UPPER", "a-b", "12345678901234567", "é"] {
            let v = doc(json!([{"type": "divider", "id": bad}]));
            assert_eq!(codes(run(&v, Author::User)), ["bad_id"], "{bad:?}");
        }
        let v = doc(json!([{"type": "divider", "id": "x"}, {"type": "divider", "id": "x"}]));
        assert_eq!(codes(run(&v, Author::User)), ["duplicate_id"]);
    }

    #[test]
    fn the_schema_is_checked_first() {
        let mut v = doc(json!([]));
        v["schema"] = json!("almend.doc/2");
        assert_eq!(codes(run(&v, Author::User)), ["newer_schema"]);
        v["schema"] = json!("almend.sheet/1");
        assert_eq!(codes(run(&v, Author::User)), ["unknown_schema"]);
    }

    #[test]
    fn unknown_and_mistyped_fields_are_refused_without_echoing_them() {
        let mut v = doc(json!([]));
        v[CANARY] = json!(CANARY);
        let e = run(&v, Author::User).unwrap_err();
        assert_eq!(e.errors[0].rule, Rule::WrongShape);
        assert!(!e.to_string().contains(CANARY));
        let v = doc(json!([{"type": CANARY}]));
        assert!(
            !run(&v, Author::User)
                .unwrap_err()
                .to_string()
                .contains(CANARY)
        );
        let v = doc(json!([{"type": "heading", "level": CANARY, "content": []}]));
        assert!(
            !run(&v, Author::User)
                .unwrap_err()
                .to_string()
                .contains(CANARY)
        );
        let e = check(CANARY.as_bytes(), Author::User).unwrap_err();
        assert!(!e.to_string().contains(CANARY));
    }

    #[test]
    fn no_finding_ever_repeats_document_text() {
        // Bad things carrying the canary in every place text can sit.
        let bad = [
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": CANARY,
                "marks": [{"type": "link", "href": format!("javascript:{CANARY}")}]}]}]),
            ),
            doc(
                json!([{"type": "paragraph", "content": [{"type": "citation", "source": CANARY}]}]),
            ),
            doc(json!([{"type": "divider", "id": CANARY}])),
            doc(json!([{"type": "image", "asset": CANARY, "alt": CANARY}])),
            doc(json!([{"type": "code", "language": CANARY.repeat(20), "text": "x"}])),
            json!({"schema": CANARY, "lang": CANARY, "title": "", "blocks": []}),
            json!({"schema": SCHEMA, "lang": CANARY, "title": CANARY.repeat(100), "blocks": [],
                "sources": [{"id": CANARY, "title": "t", "url": format!("ftp://{CANARY}")}]}),
        ];
        for v in bad {
            let e = run(&v, Author::Model).unwrap_err();
            assert!(!e.to_string().contains(CANARY), "{e}");
        }
    }

    #[test]
    fn the_review_findings_are_closed() {
        let link = |href: &str| {
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "site",
                "marks": [{"type": "link", "href": href}]}]}]),
            )
        };
        // Addresses: ASCII only, no characters that break out of an attribute, no user info.
        for bad in [
            "https://a.com/\"><x>",
            "https://a/<script>",
            "https://a.com/'x",
            "https://a.com/{x}",
            "https://a.com/\u{e9}",
            "https://\u{0430}pple.com",
            "https://trusted.com@evil.com",
            "https://[::1]/",
            "https://a.com/\u{61c}x",
            "https://a.com/\u{e0041}",
            "https://a.com/%zz",
            "https://a.com/%2",
            "https://a.com/|x",
            "https://a.com/^x",
            "https://a.com/`x",
        ] {
            assert_eq!(
                codes(run(&link(bad), Author::User)),
                ["bad_link"],
                "{bad:?}"
            );
        }
        for ok in [
            "https://a.com/p%20q?x=1&y=2#f",
            "https://xn--e1afmkfd.example/",
            "https://a.com/@user",
        ] {
            assert!(run(&link(ok), Author::User).is_ok(), "{ok}");
        }
        // mailto: addresses, subject and body only; no encoded line breaks.
        for ok in [
            "mailto:a@b.example",
            "mailto:a@b.example?subject=Hi&body=Yes",
        ] {
            assert!(run(&link(ok), Author::User).is_ok(), "{ok}");
        }
        for bad in [
            "mailto:a@b.example,c@d.example",
            "mailto:a@b.example%2Cc@d.example",
            "mailto:a@b.example;c@d.example",
            "mailto:a@b.example%3Bc@d.example",
            "mailto:a@b.example?bcc=c@d.example",
            "mailto:a@b.example?body=x%0D%0ABcc:c",
            "mailto:?subject=x",
            "mailto:a@b?subject=x%0a",
        ] {
            assert_eq!(
                codes(run(&link(bad), Author::User)),
                ["bad_link"],
                "{bad:?}"
            );
        }
        // Text: controls and direction overrides refused; tabs, line breaks and marks kept.
        let t = |text: &str| doc(json!([p(text)]));
        assert!(run(&t("a\tb\nc \u{200f}\u{200d}"), Author::User).is_ok());
        for bad in [
            "a\u{0}b",
            "a\u{7f}",
            "a\u{1b}[31m",
            "a\u{202e}b",
            "a\u{2066}b",
        ] {
            assert_eq!(codes(run(&t(bad), Author::User)), ["bad_text"], "{bad:?}");
        }
        let code =
            |l: &str, text: &str| doc(json!([{"type": "code", "language": l, "text": text}]));
        assert_eq!(
            codes(run(&code("rust", "a\u{202e}b"), Author::User)),
            ["bad_text"]
        );
        assert!(run(&code("c++", "x"), Author::User).is_ok());
        for bad in ["\"><img src=x onerror=1>", "Rust", "", &"a".repeat(33)] {
            assert_eq!(
                codes(run(&code(bad, "x"), Author::User)),
                ["bad_code_language"],
                "{bad:?}"
            );
        }
        // Titles and alt text: one visible line.
        for bad in ["a\u{0}b", "a\u{202e}b", "a\nb", " ", "a\u{200b}b"] {
            let mut v = doc(json!([]));
            v["title"] = json!(bad);
            assert!(run(&v, Author::User).is_err(), "title {bad:?}");
        }
        let img = |alt: &str| doc(json!([{"type": "image", "asset": "a".repeat(64), "alt": alt}]));
        assert_eq!(codes(run(&img("x\u{202e}y"), Author::User)), ["bad_text"]);
        // Source titles are 1 to 200 characters of plain text.
        let mut v = doc(json!([]));
        v["sources"] = json!([{"id": "s", "title": ""}]);
        assert_eq!(codes(run(&v, Author::User)), ["bad_title"]);
        v["sources"] = json!([{"id": "s", "title": "x".repeat(201)}]);
        assert_eq!(codes(run(&v, Author::User)), ["bad_title"]);
        // Source ids and block ids share one namespace.
        v["sources"] = json!([{"id": "a", "title": "t"}]);
        v["blocks"] = json!([{"type": "divider", "id": "a"}]);
        assert_eq!(codes(run(&v, Author::User)), ["duplicate_id"]);
        // A struct written as an array is not the schema.
        let arr = br#"["almend.doc/1","en","t",[],[]]"#;
        assert_eq!(
            check(arr, Author::User).unwrap_err().errors[0].rule,
            Rule::WrongShape
        );
        let mut v = doc(json!([]));
        v["sources"] = json!([["s", "t"]]);
        assert_eq!(codes(run(&v, Author::User)), ["wrong_shape"]);
        // Empty lists and items, and the node cap.
        assert_eq!(
            codes(run(
                &doc(json!([{"type": "list", "items": []}])),
                Author::User
            )),
            ["empty_list"]
        );
        assert_eq!(
            codes(run(
                &doc(json!([{"type": "list", "items": [[]]}])),
                Author::User
            )),
            ["empty_list"]
        );
        let runs = |n: usize| {
            doc(json!([{"type": "paragraph", "content":
                Value::Array((0..n).map(|_| json!({"type": "text", "text": ""})).collect())}]))
        };
        assert!(run(&runs(MAX_NODES - 1), Author::User).is_ok());
        assert_eq!(
            codes(run(&runs(MAX_NODES), Author::User)),
            ["too_many_nodes"]
        );
    }

    #[test]
    fn caps_hold_at_their_edges() {
        let many = |n: usize| {
            doc(Value::Array(
                (0..n).map(|_| json!({"type": "divider"})).collect(),
            ))
        };
        assert!(run(&many(MAX_BLOCKS), Author::User).is_ok());
        assert_eq!(
            codes(run(&many(MAX_BLOCKS + 1), Author::User)),
            ["too_many_blocks"]
        );

        // Nested blocks count too: a list of 4,999 items plus the list is 5,000.
        let items = |n: usize| {
            doc(json!([{"type": "list", "items":
                Value::Array((0..n).map(|_| json!([{"type": "divider"}])).collect())}]))
        };
        assert!(run(&items(MAX_BLOCKS - 1), Author::User).is_ok());
        assert_eq!(
            codes(run(&items(MAX_BLOCKS), Author::User)),
            ["too_many_blocks"]
        );

        let text = |n: usize| doc(json!([p(&"a".repeat(n))]));
        assert!(run(&text(MAX_TEXT_CHARS), Author::User).is_ok());
        assert_eq!(
            codes(run(&text(MAX_TEXT_CHARS + 1), Author::User)),
            ["text_too_long"]
        );
        // Characters, not bytes.
        assert!(run(&doc(json!([p(&"é".repeat(MAX_TEXT_CHARS))])), Author::User).is_ok());

        let huge = vec![b' '; MAX_JSON_BYTES + 1];
        assert_eq!(
            check(&huge, Author::User).unwrap_err().errors[0].rule,
            Rule::TooLarge
        );
    }

    #[test]
    fn nesting_is_capped() {
        fn nest(depth: usize) -> Value {
            let mut b = json!({"type": "divider"});
            for _ in 1..depth {
                b = json!({"type": "quote", "content": [b]});
            }
            b
        }
        assert!(run(&doc(json!([nest(MAX_DEPTH)])), Author::User).is_ok());
        assert_eq!(
            codes(run(&doc(json!([nest(MAX_DEPTH + 1)])), Author::User)),
            ["too_deep"]
        );

        fn lists(depth: usize) -> Value {
            let mut b = json!({"type": "divider"});
            for _ in 0..depth {
                b = json!({"type": "list", "items": [[b]]});
            }
            b
        }
        // Three lists deep is fine; the divider inside is depth 4 of 6.
        assert!(run(&doc(json!([lists(MAX_LIST_DEPTH)])), Author::User).is_ok());
        assert_eq!(
            codes(run(&doc(json!([lists(MAX_LIST_DEPTH + 1)])), Author::User)),
            ["lists_too_deep"]
        );
        // A bomb of brackets is refused by the parser, not a stack overflow.
        let bomb = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(check(bomb.as_bytes(), Author::User).is_err());
        let deep = format!(
            r#"{{"schema":"{SCHEMA}","blocks":{}{}}}"#,
            "[".repeat(500),
            "]".repeat(500)
        );
        assert!(check(deep.as_bytes(), Author::User).is_err());
    }

    #[test]
    fn tables_are_checked() {
        let cell = |t: &str| json!([{"type": "text", "text": t}]);
        let table = |header_rows: u8, columns: u8, rows: Value| {
            doc(
                json!([{"type": "table", "header_rows": header_rows, "columns": columns, "rows": rows}]),
            )
        };
        let ok = table(
            1,
            2,
            json!([[cell("a"), cell("b")], [cell("c"), cell("d")]]),
        );
        assert!(run(&ok, Author::Model).is_ok());
        // A ragged row, more header rows than rows, no columns, no rows.
        assert_eq!(
            codes(run(&table(1, 2, json!([[cell("a")]])), Author::User)),
            ["bad_table"]
        );
        assert_eq!(
            codes(run(&table(3, 1, json!([[cell("a")]])), Author::User)),
            ["bad_table"]
        );
        assert_eq!(
            codes(run(&table(1, 0, json!([[]])), Author::User)),
            ["bad_table"]
        );
        assert_eq!(
            codes(run(&table(1, 1, json!([])), Author::User)),
            ["bad_table"]
        );
        // Edges.
        let grid = |r: usize, c: usize| {
            table(
                1,
                c as u8,
                Value::Array(
                    (0..r)
                        .map(|_| Value::Array((0..c).map(|_| cell("x")).collect()))
                        .collect(),
                ),
            )
        };
        assert!(run(&grid(MAX_TABLE_ROWS, MAX_TABLE_COLUMNS), Author::User).is_ok());
        assert_eq!(
            codes(run(&grid(MAX_TABLE_ROWS + 1, 1), Author::User)),
            ["table_too_large"]
        );
        assert_eq!(
            codes(run(&grid(1, MAX_TABLE_COLUMNS + 1), Author::User)),
            ["table_too_large"]
        );
        // A header row is an error for a model and a warning for a person.
        let no_head = table(0, 1, json!([[cell("a")]]));
        assert_eq!(codes(run(&no_head, Author::Model)), ["no_header_row"]);
        let w = run(&no_head, Author::User).unwrap().warnings;
        assert_eq!(w[0].rule, Rule::NoHeaderRow);
    }

    #[test]
    fn links_are_https_http_or_mailto_only() {
        let link = |href: &str| {
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "site",
                "marks": [{"type": "link", "href": href}]}]}]),
            )
        };
        for ok in [
            "https://example.com/a?b=c#d",
            "HTTP://EXAMPLE.COM",
            "mailto:a@b.example",
        ] {
            assert!(run(&link(ok), Author::User).is_ok(), "{ok}");
        }
        for bad in [
            "javascript:alert(1)",
            "data:text/html,x",
            "file:///etc/passwd",
            "ftp://x",
            "//x.example",
            "https://",
            "https:// x.example",
            "https://x.example/a b",
            "https:///x",
            "https://.x",
            "mailto:",
            "",
            "vbscript:x",
            "https://x.example/\u{202e}evil",
            "https://x\u{200b}.example",
            "https:\\\\x.example",
            " https://x.example",
            "https://x.example\n",
        ] {
            assert_eq!(
                codes(run(&link(bad), Author::User)),
                ["bad_link"],
                "{bad:?}"
            );
        }
        // Over the length cap.
        let long = format!("https://x.example/{}", "a".repeat(MAX_HREF_CHARS));
        assert_eq!(codes(run(&link(&long), Author::User)), ["bad_link"]);
    }

    #[test]
    fn a_link_whose_text_is_the_address_is_a_warning_only() {
        let v = doc(
            json!([{"type": "paragraph", "content": [{"type": "text", "text": "click here",
            "marks": [{"type": "link", "href": "https://x.example"}]}]}]),
        );
        let ok = run(&v, Author::Model).unwrap();
        assert_eq!(ok.warnings[0].rule, Rule::LinkTextIsAnAddress);
    }

    #[test]
    fn citations_need_their_source() {
        let mut v =
            doc(json!([{"type": "paragraph", "content": [{"type": "citation", "source": "s1"}]}]));
        assert_eq!(codes(run(&v, Author::User)), ["unknown_source"]);
        v["sources"] = json!([{"id": "s1", "title": "A paper", "url": "https://x.example"}]);
        assert!(run(&v, Author::User).is_ok());
        v["sources"] = json!([{"id": "s1", "title": "a"}, {"id": "s1", "title": "b"}]);
        assert_eq!(codes(run(&v, Author::User)), ["duplicate_id"]);
        v["sources"] = json!([{"id": "s1", "title": "a", "url": "ftp://x"}]);
        assert_eq!(codes(run(&v, Author::User)), ["bad_link"]);
    }

    #[test]
    fn headings_never_skip_a_level_for_a_model() {
        let h = |level: u8| json!({"type": "heading", "level": level, "content": []});
        assert!(
            run(
                &doc(json!([h(1), h(2), h(3), h(2), h(3), h(4)])),
                Author::Model
            )
            .is_ok()
        );
        assert_eq!(
            codes(run(&doc(json!([h(2)])), Author::Model)),
            ["heading_skips_level"]
        );
        assert_eq!(
            codes(run(&doc(json!([h(1), h(3)])), Author::Model)),
            ["heading_skips_level"]
        );
        assert_eq!(codes(run(&doc(json!([h(5)])), Author::User)), ["bad_level"]);
        assert_eq!(codes(run(&doc(json!([h(0)])), Author::User)), ["bad_level"]);
        // A person can save it, with a warning.
        let ok = run(&doc(json!([h(1), h(3)])), Author::User).unwrap();
        assert_eq!(ok.warnings[0].rule, Rule::HeadingSkipsLevel);
    }

    #[test]
    fn images_need_alt_or_decorative_and_a_hash() {
        let hash = "a".repeat(64);
        let img = |extra: Value| {
            let mut v = json!({"type": "image", "asset": hash});
            for (k, val) in extra.as_object().unwrap() {
                v[k] = val.clone();
            }
            doc(json!([v]))
        };
        assert!(run(&img(json!({"alt": "A chart of sales"})), Author::Model).is_ok());
        assert!(run(&img(json!({"decorative": true})), Author::Model).is_ok());
        assert_eq!(
            codes(run(&img(json!({})), Author::Model)),
            ["needs_alt_or_decorative"]
        );
        assert_eq!(
            codes(run(&img(json!({"alt": "  "})), Author::Model)),
            ["needs_alt_or_decorative"]
        );
        assert_eq!(
            run(&img(json!({})), Author::User).unwrap().warnings.len(),
            1
        );
        let long = "x".repeat(MAX_ALT_CHARS + 1);
        assert_eq!(
            codes(run(&img(json!({"alt": long})), Author::User)),
            ["alt_too_long"]
        );
        for bad in [
            "",
            "A".repeat(64).as_str(),
            "../../etc/passwd",
            &"a".repeat(63),
            &"g".repeat(64),
        ] {
            let v = doc(json!([{"type": "image", "asset": bad, "decorative": true}]));
            assert_eq!(codes(run(&v, Author::User)), ["bad_asset"], "{bad:?}");
        }
        let many = doc(Value::Array(
            (0..=MAX_IMAGES)
                .map(|_| json!({"type": "image", "asset": hash, "decorative": true}))
                .collect(),
        ));
        assert_eq!(codes(run(&many, Author::User)), ["too_many_images"]);
    }

    #[test]
    fn title_and_language_are_checked() {
        for (lang, ok) in [
            ("en", true),
            ("pt-BR", true),
            ("zh-Hant-TW", true),
            ("", false),
            ("e", false),
            ("english", false),
            ("en_US", false),
            ("en-", false),
            ("en-<x>", false),
        ] {
            let mut v = doc(json!([]));
            v["lang"] = json!(lang);
            assert_eq!(run(&v, Author::User).is_ok(), ok, "{lang:?}");
        }
        let mut v = doc(json!([]));
        v["title"] = json!("");
        assert_eq!(codes(run(&v, Author::User)), ["bad_title"]);
        v["title"] = json!("x".repeat(MAX_TITLE_CHARS + 1));
        assert_eq!(codes(run(&v, Author::User)), ["bad_title"]);
    }

    #[test]
    fn marks_are_capped() {
        let marks = |n: usize| {
            doc(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "x",
                "marks": Value::Array((0..n).map(|_| json!({"type": "bold"})).collect())}]}]),
            )
        };
        assert!(run(&marks(MAX_MARKS), Author::User).is_ok());
        assert_eq!(
            codes(run(&marks(MAX_MARKS + 1), Author::User)),
            ["too_many_marks"]
        );
    }

    #[test]
    fn a_refusal_lists_a_bounded_number_of_findings() {
        let v = doc(Value::Array(
            (0..100)
                .map(|_| json!({"type": "divider", "id": "BAD"}))
                .collect(),
        ));
        assert_eq!(
            run(&v, Author::User).unwrap_err().errors.len(),
            MAX_FINDINGS
        );
    }

    #[test]
    fn findings_read_as_a_path_and_a_rule() {
        let v = doc(json!([p("x"), p("y"), p("z"), p("w"),
            {"type": "heading", "level": 9, "content": []}]));
        let e = run(&v, Author::Model).unwrap_err();
        assert_eq!(e.to_string(), "`blocks[4].level`: headings are 1 to 4");
    }

    /// A tiny deterministic generator, so the fuzz run is the same every time (no dependency).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    fn seed_doc() -> Vec<u8> {
        let hash = "b".repeat(64);
        doc(json!([
            {"type": "heading", "level": 1, "content": [{"type": "text", "text": CANARY}]},
            {"type": "paragraph", "content": [
                {"type": "text", "text": "a", "marks": [{"type": "bold"}, {"type": "link", "href": "https://x.example"}]},
                {"type": "citation", "source": "s1"}]},
            {"type": "list", "ordered": false, "items": [[p("i")], [p("j")]]},
            {"type": "table", "header_rows": 1, "columns": 2, "rows":
                [[[{"type": "text", "text": "h"}], [{"type": "text", "text": "k"}]],
                 [[{"type": "text", "text": "1"}], [{"type": "text", "text": "2"}]]]},
            {"type": "image", "asset": hash, "alt": "alt text"},
            {"type": "quote", "content": [p("q")]},
            {"type": "code", "language": "rust", "text": "fn main() {}"},
            {"type": "callout", "kind": "info", "content": [p("c")]},
            {"type": "divider"}, {"type": "page_break"},
        ]))
        .to_string()
        .replace("\"blocks\"", "\"sources\":[{\"id\":\"s1\",\"title\":\"S\"}],\"blocks\"")
        .into_bytes()
    }

    #[test]
    fn the_seed_document_is_valid() {
        let ok = check(&seed_doc(), Author::Model).unwrap();
        assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    }

    /// Mutated documents never panic, never hang, and whatever is accepted checks again to the
    /// same thing; no refusal repeats the text planted in the seed.
    #[test]
    fn mutated_documents_never_panic_and_accepted_ones_are_stable() {
        let seed = seed_doc();
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let tokens: [&[u8]; 12] = [
            b"[",
            b"]",
            b"{",
            b"}",
            b"\"",
            b",",
            b":",
            b"null",
            b"-1",
            b"99999999999",
            b"\\u0000",
            b"\"type\"",
        ];
        let (mut accepted, mut refused) = (0, 0);
        for _ in 0..20_000 {
            let mut b = seed.clone();
            for _ in 0..=rng.below(4) {
                if b.is_empty() {
                    break;
                }
                let at = rng.below(b.len());
                match rng.below(5) {
                    0 => b[at] = (rng.next() & 0xff) as u8,
                    1 => {
                        b.remove(at);
                    }
                    2 => {
                        let t = tokens[rng.below(tokens.len())];
                        b.splice(at..at, t.iter().copied());
                    }
                    3 => {
                        let end = (at + rng.below(40)).min(b.len());
                        let chunk = b[at..end].to_vec();
                        b.splice(at..at, chunk);
                    }
                    _ => b.truncate(at.max(1)),
                }
            }
            for who in [Author::Model, Author::User] {
                match check(&b, who) {
                    Ok(c) => {
                        accepted += 1;
                        let again = check(c.to_json().as_bytes(), who)
                            .expect("an accepted document checks again");
                        assert_eq!(again.doc, c.doc);
                    }
                    Err(e) => {
                        refused += 1;
                        assert!(!e.errors.is_empty() && e.errors.len() <= MAX_FINDINGS);
                        let shown = e.to_string();
                        assert!(
                            !shown.contains(CANARY) && !shown.contains("fn main"),
                            "{shown}"
                        );
                    }
                }
            }
        }
        // The run exercised both outcomes.
        assert!(
            accepted > 100 && refused > 100,
            "{accepted} accepted, {refused} refused"
        );
    }
}
