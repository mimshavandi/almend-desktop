//! Add-on views (ADR-0013 §9.3 and §10): screens an add-on describes as a tree of blocks and
//! the host draws with the design system's components, on the desktop and on paired devices.
//!
//! - A view is registered with a [`ViewDecl`] and a [`ViewHandler`], which runs at the `read`
//!   tier: it can read the add-on's own data and run its models, nothing more.
//! - The handler returns a [`ViewDocument`]: plain, serialisable data from a fixed set of
//!   [`Block`]s. Every string is plain text, drawn as text: no markup, HTML, script or links.
//! - An [`Action`] is one of the add-on's own tools (run through the executor, with the user's
//!   approval choices), another of its views, or a [`HostVerb`], which only opens one of the
//!   host's own screens.
//! - Text a model wrote is a [`Block::ModelText`] that names its run by a [`ReceiptId`]; the
//!   host draws the model's badge from it. The add-on never writes that badge.
//!
//! The host checks every document with [`ViewDocument::validate`] before drawing it. A host
//! that meets a block or verb kind it doesn't know draws "Update Demios to see this part"
//! in its place ([`Block::Unsupported`], [`HostVerb::Unsupported`]), never nothing.

use crate::error::PluginError;
use crate::host::Host;
use crate::id::check_name;
use crate::{BoxFuture, Id, ModelSlot};
use serde::{Deserialize, Serialize};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_security::confusable_detection::skeleton;

/// The most blocks one document can have, counting those inside sections.
pub const MAX_BLOCKS: usize = 200;
/// The deepest blocks can nest (a top-level block is level 1).
pub const MAX_DEPTH: usize = 4;
/// The longest text in a block, in characters.
pub const MAX_TEXT: usize = 2_000;
/// The longest draft body, in characters.
pub const MAX_DRAFT_BODY: usize = 20_000;
/// The most actions on one item.
pub const MAX_ITEM_ACTIONS: usize = 10;
/// The most actions on one notice.
pub const MAX_NOTICE_ACTIONS: usize = 2;
/// The most badges on one item, and their longest text.
pub const MAX_BADGES: usize = 3;
/// See [`MAX_BADGES`].
pub const MAX_BADGE_CHARS: usize = 32;
/// The longest section title and subtitle.
pub const MAX_SECTION_TITLE: usize = 200;
/// See [`MAX_SECTION_TITLE`].
pub const MAX_SECTION_SUBTITLE: usize = 300;
/// The most lines in a model text block, and their longest text.
pub const MAX_MODEL_LINES: usize = 20;
/// See [`MAX_MODEL_LINES`].
pub const MAX_MODEL_LINE_CHARS: usize = 500;
/// The longest `source` of a model text block ("your mail").
pub const MAX_SOURCE_CHARS: usize = 40;
/// The longest label of an `open_addon_setting` button.
pub const MAX_SETTING_LABEL: usize = 24;
/// The longest label of an action that is a tool or a view.
pub const MAX_ACTION_LABEL: usize = 40;
/// The longest thread id of `open_mail_thread`.
pub const MAX_THREAD_ID: usize = 256;
/// The most entries in one item list or key-value block.
pub const MAX_LIST_ENTRIES: usize = 50;
/// The most fields in one draft.
pub const MAX_DRAFT_FIELDS: usize = 20;
/// The longest label of a model text line ("Ruben Osei, you're waiting for").
pub const MAX_MODEL_LABEL: usize = 60;
/// The most characters of text in one whole document, all blocks together.
pub const MAX_DOCUMENT_CHARS: usize = 100_000;
/// The largest arguments of a tool action, as JSON bytes.
pub const MAX_TOOL_ARGUMENTS: usize = 4_096;
/// Words a badge may not hold (any case): the host's own marks, such as the model badge
/// "On this device · Qwen3 8B", are drawn only by the host.
pub const RESERVED_BADGE_WORDS: &[&str] = &[
    "on this device",
    "cloud",
    "model",
    "almend",
    "demios",
    "verified",
    "·",
];
/// A view may ask to be drawn again at most once in this many seconds; more often is
/// coalesced into one redraw (ADR-0013 §10.5).
pub const CHANGED_MIN_INTERVAL_SECS: u64 = 5;

/// Where a view is shown.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Placement {
    /// Its own entry in the sidebar.
    Sidebar,
    /// A section of Settings › Add-ons › the add-on.
    Settings,
}

/// A view, as the add-on declares it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewDecl {
    /// The view's id within the add-on, `[a-z][a-z0-9_]*`.
    pub id: String,
    /// Its title, in the sidebar or Settings.
    pub title: String,
    /// Where it appears.
    pub placement: Placement,
}

impl ViewDecl {
    /// A view with this id, title and placement.
    pub fn new(id: impl Into<String>, title: impl Into<String>, placement: Placement) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            placement,
        }
    }
}

/// Draws a view. The `Host` it gets is limited to the `read` tier.
pub trait ViewHandler: Send + Sync {
    /// Returns the view's document.
    fn render<'a>(&'a self, host: &'a Host) -> BoxFuture<'a, Result<ViewDocument, PluginError>>;
}

/// A model run the host recorded ([`crate::host::Model::run_with_receipt`]). The host draws
/// the model's badge from it; it refuses a receipt of another add-on or one it no longer has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReceiptId(pub Id);

/// What a view shows: blocks, top to bottom.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViewDocument {
    /// The blocks.
    pub blocks: Vec<Block>,
}

impl ViewDocument {
    /// A document of these blocks.
    pub fn new(blocks: Vec<Block>) -> Self {
        Self { blocks }
    }
}

/// One block. Every string is plain text.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    /// A heading.
    Heading {
        /// Its text.
        text: String,
    },
    /// A paragraph.
    Text {
        /// Its text.
        text: String,
    },
    /// A notice, with at most [`MAX_NOTICE_ACTIONS`] actions.
    Notice {
        /// Information, warning or error.
        tone: Tone,
        /// Its text.
        text: String,
        /// Its buttons.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        actions: Vec<Action>,
    },
    /// A list of keys and their values. A key is never model text.
    KeyValue {
        /// The pairs, in order.
        entries: Vec<KeyValue>,
    },
    /// A list of items.
    Items {
        /// The items, in order.
        items: Vec<Item>,
    },
    /// A draft for review: labelled fields, a body, and what changed since an earlier version.
    Draft {
        /// Labelled fields ("To", "Subject").
        #[serde(default)]
        fields: Vec<KeyValue>,
        /// The body (at most [`MAX_DRAFT_BODY`] characters).
        body: String,
        /// The earlier body, if any: the host shows the difference.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        previous_body: Option<String>,
    },
    /// Nothing to show yet.
    Empty {
        /// Its title.
        title: String,
        /// Its text.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
    },
    /// A card and a region named by its title, holding blocks (§10.1).
    Section {
        /// Its title (at most [`MAX_SECTION_TITLE`] characters).
        title: String,
        /// Its subtitle (at most [`MAX_SECTION_SUBTITLE`] characters).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subtitle: Option<String>,
        /// The blocks inside.
        blocks: Vec<Block>,
    },
    /// Lines a model wrote (§10.3). The host draws the model's badge from `receipt` and its
    /// own note under it, which the add-on can't turn off. The lines' texts must come from
    /// that run's answer ([`lines_from_answer`]), and a receipt badges one block per
    /// document; otherwise the host draws "the model that wrote it isn't known" in its
    /// place. The badge says a model wrote the text, from the add-on's prompt: it doesn't
    /// say the add-on couldn't have asked for those words.
    ModelText {
        /// The run that wrote it.
        receipt: ReceiptId,
        /// Where the model read from, for the note ("your mail"), at most
        /// [`MAX_SOURCE_CHARS`] characters.
        source: String,
        /// Whether the add-on knows the text is complete.
        completeness: Completeness,
        /// The lines (at most [`MAX_MODEL_LINES`]).
        lines: Vec<ModelLine>,
    },
    /// A part that isn't ready yet, drawn as a skeleton (§10.5).
    Loading {
        /// What it stands for, for screen readers.
        label: String,
        /// How big the skeleton is.
        size: LoadingSize,
    },
    /// A block kind this host doesn't know (from a newer add-on API). Drawn as "Update
    /// Demios to see this part", never dropped.
    #[serde(other)]
    Unsupported,
}

/// A notice's tone.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// Information.
    Info,
    /// Something to watch.
    Warning,
    /// Something failed.
    Error,
}

/// A key and its value.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyValue {
    /// The key.
    pub key: String,
    /// The value.
    pub value: String,
}

impl KeyValue {
    /// A pair.
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

/// One item of an item list.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Its title; with its first badge, it names the item for screen readers.
    pub title: String,
    /// A line under the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Why it's here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Short neutral badges (at most [`MAX_BADGES`], each at most [`MAX_BADGE_CHARS`]
    /// characters). The host always draws them in the neutral tone (§10.2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub badges: Vec<String>,
    /// Its buttons (at most [`MAX_ITEM_ACTIONS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
}

impl Item {
    /// An item with a title and nothing else.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            subtitle: None,
            reason: None,
            badges: Vec::new(),
            actions: Vec::new(),
        }
    }
}

/// Whether model text is known to be complete (§10.3).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Completeness {
    /// Complete: the note leaves out "and may be incomplete".
    Complete,
    /// The usual case for text a model found.
    MayBeIncomplete,
}

/// One line a model wrote, under a label the add-on wrote.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelLine {
    /// The add-on's label ("You're waiting for").
    pub label: String,
    /// The model's text (at most [`MAX_MODEL_LINE_CHARS`] characters).
    pub text: String,
}

impl ModelLine {
    /// A line.
    pub fn new(label: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            text: text.into(),
        }
    }
}

/// How big a loading skeleton is.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "count", rename_all = "snake_case")]
pub enum LoadingSize {
    /// 1 to 6 lines.
    Lines(u8),
    /// A whole section.
    Section,
}

/// A button.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Runs one of the add-on's own tools through the executor, at the tool's tier, with the
    /// user's approval choices for this view (scope `plugin:<id>:view:<view>`).
    Tool {
        /// The tool's name within the add-on.
        tool: String,
        /// Its arguments.
        arguments: serde_json::Value,
        /// The button's label (at most [`MAX_ACTION_LABEL`] characters).
        label: String,
    },
    /// Opens another of the add-on's views.
    View {
        /// The view's id.
        view: String,
        /// The button's label (at most [`MAX_ACTION_LABEL`] characters).
        label: String,
    },
    /// Opens one of the host's own screens (§10.4). The host writes the label.
    Verb {
        /// The verb and its arguments.
        verb: HostVerb,
    },
}

/// A host action from a fixed list (§10.4). Each one only opens one of the host's own
/// screens, or a page through the link confirmation; it runs no tool. The host checks the
/// arguments before it draws the button and again when it's pressed, and writes the label.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "snake_case")]
pub enum HostVerb {
    /// Opens a mail thread in the browser, at an address the host builds from the tool
    /// server's Connect entry. Labelled "Open", named "Open last mail with {item title}".
    OpenMailThread {
        /// The tool server's id; the add-on must be allowed to call it.
        server: String,
        /// The thread id: at most [`MAX_THREAD_ID`] characters of `[A-Za-z0-9_-]`.
        thread: String,
    },
    /// Opens the model choice of `slot` in Settings. Labelled "Choose a model".
    ChooseModel {
        /// The slot.
        slot: ModelSlot,
    },
    /// Opens Settings › Add-ons › this add-on at one of its own fields.
    OpenAddonSetting {
        /// The field's key in the add-on's settings panel.
        key: String,
        /// The add-on's label (at most [`MAX_SETTING_LABEL`] characters, "Raise budget").
        label: String,
    },
    /// A verb this host doesn't know: it draws "Update Demios to use this" in its place.
    #[serde(other)]
    Unsupported,
}

/// What a document may refer to: the add-on's own tools, views and setting keys.
#[derive(Clone, Copy, Debug)]
pub struct Known<'a> {
    /// Its tools' names.
    pub tools: &'a [&'a str],
    /// Its views' ids.
    pub views: &'a [&'a str],
    /// Its settings keys.
    pub settings: &'a [&'a str],
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// Control characters (but line breaks and tabs) and the bidirectional controls, which could
/// reorder or hide what the user reads.
pub(crate) fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(
            c,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{2069}'
                | '\u{FEFF}'
                // Hangul fillers: they draw as blanks.
                | '\u{115F}'
                | '\u{1160}'
                | '\u{3164}'
                | '\u{FFA0}'
                // Other characters that draw as blanks but aren't spaces.
                | '\u{2800}'
                | '\u{180E}'
        )
}

/// Text as compared with [`RESERVED_BADGE_WORDS`], so look-alikes of the host's marks match
/// them. NFKC (fullwidth and compatibility forms become plain ones), then the UTS #39
/// confusables skeleton (Cyrillic "С" is "C"), combining marks dropped (precomposed accents
/// too), lower case, any run of any kind of space as one space (a page collapses them, so
/// "On  this device" looks like the host's mark), and the dots that look like "·" as "·" (a full stop only when it stands alone between spaces).
///
/// The skeleton reads capitals and lower case differently ("I" is "l", "i" isn't; "m" is "rn",
/// "M" isn't), so a text gets two forms, lower-cased before the skeleton and after it, and
/// matches if either holds a word. The words are folded the first way.
fn badge_skeletons(badge: &str) -> [String; 2] {
    let normal: String = badge.nfkc().collect();
    let lower_first: String = normal.chars().flat_map(char::to_lowercase).collect();
    let skeleton_first: String = skeleton(&normal).flat_map(char::to_lowercase).collect();
    [fold(&lower_first), fold(&skeleton_first)]
}

fn fold(s: &str) -> String {
    let chars: Vec<char> = skeleton(s)
        .flat_map(char::to_lowercase)
        .filter(|c| !is_combining_mark(*c))
        .collect();
    // A full stop is the host's "·" only when it stands alone between spaces ("a . b"); inside
    // honest text ("v1.2", "Dr. Smith") it's a full stop.
    let alone = |i: usize| {
        let space = |j: Option<usize>| j.is_none_or(|j| chars[j].is_whitespace());
        space(i.checked_sub(1)) && space((i + 1 < chars.len()).then_some(i + 1))
    };
    let folded: String = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| match c {
            '•' | '⋅' | '∙' | '・' | '･' | '‧' | '⸱' => '·',
            '.' if alone(i) => '·',
            c => c,
        })
        .collect();
    // "l" and "i" are one letter here: the skeleton reads a capital "I" as "l", so text that
    // mixes capitals and look-alikes can come out either way.
    folded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('l', "i")
}

/// Refuses text that says one of the host's own marks ([`RESERVED_BADGE_WORDS`]), so a badge
/// or a label can't pass for the model's badge drawn beside it.
fn no_host_marks(what: &str, s: &str) -> Result<(), PluginError> {
    let forms = badge_skeletons(s);
    match RESERVED_BADGE_WORDS.iter().find(|w| {
        let word = badge_skeletons(w)[0].clone();
        forms.iter().any(|f| f.contains(&word))
    }) {
        Some(w) => Err(PluginError::invalid(format!(
            "{what} says \"{w}\", which only the app's own marks say"
        ))),
        None => Ok(()),
    }
}

/// Whether the model text lines `texts` come from `answer`, in its order: each is one whole
/// line of the answer, or what follows the first ": " or a leading "- " or "* " of one, so
/// an add-on can split the answer into labelled lines but not pick words out of it. An
/// empty line never does.
pub fn lines_from_answer<'a>(answer: &str, texts: impl IntoIterator<Item = &'a str>) -> bool {
    let mut rest = answer.lines().map(str::trim).filter(|l| !l.is_empty());
    texts.into_iter().all(|t| {
        let t = t.trim();
        !t.is_empty()
            && rest.any(|l| {
                let bullet = l.strip_prefix("- ").or_else(|| l.strip_prefix("* "));
                let after = l.split_once(": ").map(|(_, r)| r.trim());
                l == t || bullet.map(str::trim) == Some(t) || after == Some(t)
            })
    })
}

/// One string's form: at most `max` characters, none of them [`hidden`].
fn text_ok(what: &str, s: &str, max: usize) -> Result<(), PluginError> {
    if chars(s) > max {
        return Err(PluginError::invalid(format!(
            "{what} is longer than {max} characters"
        )));
    }
    if s.chars().any(hidden) {
        return Err(PluginError::invalid(format!(
            "{what} has a control or text-direction character"
        )));
    }
    Ok(())
}

/// The running totals of one document's check.
struct Check<'a> {
    known: Known<'a>,
    blocks: usize,
    chars: usize,
}

impl Check<'_> {
    /// [`text_ok`], counted against [`MAX_DOCUMENT_CHARS`].
    fn text(&mut self, what: &str, s: &str, max: usize) -> Result<(), PluginError> {
        text_ok(what, s, max)?;
        self.chars += chars(s);
        if self.chars > MAX_DOCUMENT_CHARS {
            return Err(PluginError::invalid(format!(
                "A view has more than {MAX_DOCUMENT_CHARS} characters of text"
            )));
        }
        Ok(())
    }
}

fn at_most(what: &str, n: usize, max: usize) -> Result<(), PluginError> {
    if n > max {
        return Err(PluginError::invalid(format!(
            "{what} has more than {max} entries"
        )));
    }
    Ok(())
}

impl ViewDocument {
    /// The model receipts its model text blocks name, sections included. The host resolves
    /// each to the model's badge and refuses one of another add-on or one it doesn't have.
    pub fn receipts(&self) -> Vec<ReceiptId> {
        fn walk(blocks: &[Block], out: &mut Vec<ReceiptId>) {
            for b in blocks {
                match b {
                    Block::ModelText { receipt, .. } => out.push(*receipt),
                    Block::Section { blocks, .. } => walk(blocks, out),
                    _ => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.blocks, &mut out);
        out
    }

    /// Checks the document against the limits and against what the add-on registered: at most
    /// [`MAX_BLOCKS`] blocks, [`MAX_DEPTH`] levels and [`MAX_DOCUMENT_CHARS`] of text, the
    /// per-block limits, no control or text-direction characters, no badge that imitates the
    /// host's marks, and actions naming only its own tools, views and settings, with verb
    /// arguments in their form. A document that fails is not drawn at all.
    pub fn validate(&self, known: Known<'_>) -> Result<(), PluginError> {
        let mut c = Check {
            known,
            blocks: 0,
            chars: 0,
        };
        check_blocks(&self.blocks, 1, &mut c)
    }
}

fn check_blocks(blocks: &[Block], depth: usize, c: &mut Check<'_>) -> Result<(), PluginError> {
    if blocks.is_empty() {
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Err(PluginError::invalid(format!(
            "A view nests blocks more than {MAX_DEPTH} levels deep"
        )));
    }
    for b in blocks {
        c.blocks += 1;
        if c.blocks > MAX_BLOCKS {
            return Err(PluginError::invalid(format!(
                "A view has more than {MAX_BLOCKS} blocks"
            )));
        }
        check_block(b, depth, c)?;
    }
    Ok(())
}

fn check_block(b: &Block, depth: usize, c: &mut Check<'_>) -> Result<(), PluginError> {
    match b {
        Block::Heading { text } | Block::Text { text } => c.text("A text block", text, MAX_TEXT),
        Block::Notice { text, actions, .. } => {
            c.text("A notice", text, MAX_TEXT)?;
            if actions.len() > MAX_NOTICE_ACTIONS {
                return Err(PluginError::invalid(format!(
                    "A notice has more than {MAX_NOTICE_ACTIONS} actions"
                )));
            }
            actions.iter().try_for_each(|a| check_action(a, c))
        }
        Block::KeyValue { entries } => {
            at_most("A key-value block", entries.len(), MAX_LIST_ENTRIES)?;
            entries.iter().try_for_each(|e| {
                c.text("A key", &e.key, MAX_TEXT)?;
                c.text("A value", &e.value, MAX_TEXT)
            })
        }
        Block::Items { items } => {
            at_most("An item list", items.len(), MAX_LIST_ENTRIES)?;
            items.iter().try_for_each(|i| {
                c.text("An item title", &i.title, MAX_TEXT)?;
                for t in [&i.subtitle, &i.reason].into_iter().flatten() {
                    c.text("An item's text", t, MAX_TEXT)?;
                }
                if i.badges.len() > MAX_BADGES {
                    return Err(PluginError::invalid(format!(
                        "An item has more than {MAX_BADGES} badges"
                    )));
                }
                for badge in &i.badges {
                    if badge.trim().is_empty() {
                        return Err(PluginError::invalid("A badge is empty"));
                    }
                    c.text("A badge", badge, MAX_BADGE_CHARS)?;
                    no_host_marks("A badge", badge)?;
                }
                if i.actions.len() > MAX_ITEM_ACTIONS {
                    return Err(PluginError::invalid(format!(
                        "An item has more than {MAX_ITEM_ACTIONS} actions"
                    )));
                }
                i.actions.iter().try_for_each(|a| check_action(a, c))
            })
        }
        Block::Draft {
            fields,
            body,
            previous_body,
        } => {
            at_most("A draft", fields.len(), MAX_DRAFT_FIELDS)?;
            fields.iter().try_for_each(|e| {
                c.text("A draft field", &e.key, MAX_TEXT)?;
                c.text("A draft field", &e.value, MAX_TEXT)
            })?;
            c.text("A draft body", body, MAX_DRAFT_BODY)?;
            previous_body
                .iter()
                .try_for_each(|p| c.text("An earlier draft body", p, MAX_DRAFT_BODY))
        }
        Block::Empty { title, text } => {
            c.text("An empty state's title", title, MAX_TEXT)?;
            text.iter()
                .try_for_each(|t| c.text("An empty state's text", t, MAX_TEXT))
        }
        Block::Section {
            title,
            subtitle,
            blocks,
        } => {
            if title.trim().is_empty() {
                return Err(PluginError::invalid("A section needs a title"));
            }
            c.text("A section title", title, MAX_SECTION_TITLE)?;
            subtitle
                .iter()
                .try_for_each(|s| c.text("A section subtitle", s, MAX_SECTION_SUBTITLE))?;
            check_blocks(blocks, depth + 1, c)
        }
        Block::ModelText { source, lines, .. } => {
            if source.trim().is_empty() {
                return Err(PluginError::invalid(
                    "Model text needs a source (\"your mail\")",
                ));
            }
            c.text("A model text source", source, MAX_SOURCE_CHARS)?;
            no_host_marks("A model text source", source)?;
            if lines.is_empty() || lines.len() > MAX_MODEL_LINES {
                return Err(PluginError::invalid(format!(
                    "Model text has 1 to {MAX_MODEL_LINES} lines"
                )));
            }
            lines.iter().try_for_each(|l| {
                c.text("A model text label", &l.label, MAX_MODEL_LABEL)?;
                no_host_marks("A model text label", &l.label)?;
                if l.text.trim().is_empty() {
                    return Err(PluginError::invalid("A model text line is empty"));
                }
                c.text("A model text line", &l.text, MAX_MODEL_LINE_CHARS)
            })
        }
        Block::Loading { label, size } => {
            if label.trim().is_empty() {
                return Err(PluginError::invalid("A loading block needs a label"));
            }
            c.text("A loading label", label, MAX_TEXT)?;
            match size {
                LoadingSize::Lines(n) if !(1..=6).contains(n) => Err(PluginError::invalid(
                    "A loading block is 1 to 6 lines, or a section",
                )),
                _ => Ok(()),
            }
        }
        // Drawn as "Update Demios to see this part".
        Block::Unsupported => Ok(()),
    }
}

fn check_action(a: &Action, c: &mut Check<'_>) -> Result<(), PluginError> {
    let known = c.known;
    match a {
        Action::Tool {
            tool,
            label,
            arguments,
        } => {
            check_name("tool name", tool)?;
            if !known.tools.contains(&tool.as_str()) {
                return Err(PluginError::invalid(format!(
                    "An action names the tool `{tool}`, which this add-on doesn't have"
                )));
            }
            if arguments.to_string().len() > MAX_TOOL_ARGUMENTS {
                return Err(PluginError::invalid(format!(
                    "A tool action's arguments are larger than {MAX_TOOL_ARGUMENTS} bytes"
                )));
            }
            check_label(label)
        }
        Action::View { view, label } => {
            if !known.views.contains(&view.as_str()) {
                return Err(PluginError::invalid(format!(
                    "An action opens the view `{view}`, which this add-on doesn't have"
                )));
            }
            check_label(label)
        }
        Action::Verb { verb } => check_verb(verb, known),
    }
}

fn check_label(label: &str) -> Result<(), PluginError> {
    if label.trim().is_empty() {
        return Err(PluginError::invalid("An action needs a label"));
    }
    text_ok("An action's label", label, MAX_ACTION_LABEL)
}

/// A verb's arguments in their form (§10.4). The host also checks, before drawing and on
/// press, what only it knows: that the add-on may call the server, and that the server's
/// Connect entry has a thread address template.
pub fn check_verb(verb: &HostVerb, known: Known<'_>) -> Result<(), PluginError> {
    match verb {
        HostVerb::OpenMailThread { server, thread } => {
            if server.is_empty() || server.len() > 128 || server.chars().any(hidden) {
                return Err(PluginError::invalid("open_mail_thread needs a server id"));
            }
            if thread.is_empty()
                || thread.len() > MAX_THREAD_ID
                || !thread
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            {
                return Err(PluginError::invalid(format!(
                    "open_mail_thread needs a thread id of 1 to {MAX_THREAD_ID} characters of \
                     A-Z, a-z, 0-9, `_` and `-`"
                )));
            }
            Ok(())
        }
        HostVerb::ChooseModel { .. } => Ok(()),
        HostVerb::OpenAddonSetting { key, label } => {
            if !known.settings.contains(&key.as_str()) {
                return Err(PluginError::invalid(format!(
                    "open_addon_setting names `{key}`, which isn't in this add-on's settings"
                )));
            }
            if label.trim().is_empty() {
                return Err(PluginError::invalid("open_addon_setting needs a label"));
            }
            text_ok("open_addon_setting's label", label, MAX_SETTING_LABEL)
        }
        // Drawn as "Update Demios to use this".
        HostVerb::Unsupported => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KNOWN: Known<'static> = Known {
        tools: &["archive"],
        views: &[],
        settings: &[],
    };

    fn check(blocks: Vec<Block>) -> Result<(), PluginError> {
        ViewDocument::new(blocks).validate(KNOWN)
    }

    fn text(t: &str) -> Block {
        Block::Text { text: t.into() }
    }

    #[test]
    fn hidden_characters_are_refused_but_line_breaks_are_not() {
        assert!(check(vec![text("two\nlines\tand a tab")]).is_ok());
        for bad in [
            "bell\u{7}",
            "evil\u{202E}txt.exe",
            "a\u{2066}b",
            "a\u{200F}b",
            "Cl\u{200B}oud",
            "a\u{2028}b",
            "a\u{3164}b",
            "a\u{115F}b",
            "a\u{1160}b",
            "a\u{FFA0}b",
            "8B \u{2800}.\u{2800} local",
            "8B \u{180E}.\u{180E} local",
        ] {
            let e = check(vec![text(bad)]).unwrap_err();
            assert!(
                e.message.contains("text-direction"),
                "{bad:?}: {}",
                e.message
            );
        }
    }

    #[test]
    fn badges_cannot_imitate_the_hosts_marks() {
        for bad in [
            "On this device",
            "On\u{00A0}this device",
            "Cloud",
            "Qwen3 8B · local",
            "Qwen3 8B • x",
            "Qwen3 8B . local",
            ".",
            // U+00B7 and each look-alike, between words and alone.
            "Qwen3 8B \u{00B7} local",
            "Qwen3 8B \u{2022} local",
            "Qwen3 8B \u{2219} local",
            "Qwen3 8B \u{22C5} local",
            "Qwen3 8B \u{30FB} local",
            "Qwen3 8B \u{FF65} local",
            "Qwen3 8B\u{2219}local",
            "\u{22C5}",
            "Verified",
        ] {
            let mut i = Item::new("Ruben");
            i.badges = vec![bad.into()];
            assert!(
                check(vec![Block::Items { items: vec![i] }]).is_err(),
                "{bad}"
            );
        }
        let mut i = Item::new("Ruben");
        i.badges = vec!["Accepted".into()];
        assert!(check(vec![Block::Items { items: vec![i] }]).is_ok());
    }

    #[test]
    fn lists_a_whole_document_and_tool_arguments_have_limits() {
        let items = (0..=MAX_LIST_ENTRIES).map(|_| Item::new("x")).collect();
        assert!(check(vec![Block::Items { items }]).is_err());
        let entries = (0..=MAX_LIST_ENTRIES)
            .map(|_| KeyValue::new("k", "v"))
            .collect();
        assert!(check(vec![Block::KeyValue { entries }]).is_err());
        let fields = (0..=MAX_DRAFT_FIELDS)
            .map(|_| KeyValue::new("k", "v"))
            .collect();
        let draft = Block::Draft {
            fields,
            body: "b".into(),
            previous_body: None,
        };
        assert!(check(vec![draft]).is_err());

        // Each block within its limit, but too much text all together.
        let big = "x".repeat(MAX_TEXT);
        let blocks = (0..=MAX_DOCUMENT_CHARS / MAX_TEXT)
            .map(|_| text(&big))
            .collect();
        let e = check(blocks).unwrap_err();
        assert!(e.message.contains("characters of text"), "{}", e.message);

        let tool = |arguments| {
            let mut i = Item::new("Mail");
            i.actions = vec![Action::Tool {
                tool: "archive".into(),
                arguments,
                label: "Archive".into(),
            }];
            vec![Block::Items { items: vec![i] }]
        };
        assert!(check(tool(serde_json::json!({ "id": "m1" }))).is_ok());
        let huge = serde_json::json!({ "id": "x".repeat(MAX_TOOL_ARGUMENTS) });
        assert!(check(tool(huge)).is_err());
    }

    #[test]
    fn a_model_lines_label_cannot_imitate_the_models_badge() {
        let block = |label: &str| Block::ModelText {
            receipt: ReceiptId(Id::new()),
            source: "your mail".into(),
            completeness: Completeness::MayBeIncomplete,
            lines: vec![ModelLine::new(label, "access")],
        };
        for bad in [
            "On this device · Qwen3 8B",
            "On\u{00A0}this device",
            "On  this device",
            "On \t this\u{2003}device",
            "Cloud",
            "Verified",
            // Look-alike letters (#670): Cyrillic С/о, fullwidth, a combining mark, and a
            // Greek omicron in "model".
            "\u{0421}loud",
            "Cl\u{043E}ud",
            "\u{FF23}loud",
            "On this dev\u{0456}ce",
            "Cloud\u{0301}",
            "m\u{03BF}del",
            // Precomposed accents, and a capital I for l.
            "Cl\u{00F3}ud",
            "Verif\u{00ED}ed",
            "CIoud",
            "aImend",
            // Capitals the skeleton leaves alone (it maps "m" to "rn" but not "M").
            "Model",
            "MODEL",
            "ALMEND",
            "DEMIOS",
            // Greek capitals mixed with a capital I.
            "D\u{0395}MIOS",
            "V\u{0395}RIFIED",
            "V\u{0395}RIF\u{0399}ED",
            "\u{0391}LMEND",
            "CL\u{039F}UD",
            // Hangul fillers draw as blanks.
            "On\u{3164}this device",
            // The model line label and the note's source can't draw the host's "·" either.
            "Qwen3 8B \u{00B7} local",
            "Qwen3 8B \u{2022} local",
            "Qwen3 8B \u{2219} local",
            "Qwen3 8B \u{22C5} local",
            "Qwen3 8B \u{30FB} local",
            "Qwen3 8B \u{FF65} local",
        ] {
            assert!(check(vec![block(bad)]).is_err(), "{bad}");
            // The note's source is drawn beside the badge too.
            let source = Block::ModelText {
                receipt: ReceiptId(Id::new()),
                source: bad.into(),
                completeness: Completeness::MayBeIncomplete,
                lines: vec![ModelLine::new("Ruben", "access")],
            };
            assert!(check(vec![source]).is_err(), "source {bad}");
        }
        assert!(check(vec![block("Ruben Osei, you're waiting for")]).is_ok());
        // Ordinary words with l or i are still fine.
        for ok in [
            "Inbox",
            "Clean",
            "Hello",
            "Bill",
            "v1.2",
            "Dr. Smith",
            "Q3 plan.",
            "Ends.",
        ] {
            assert!(check(vec![block(ok)]).is_ok(), "{ok}");
        }
        // An accented name is still fine.
        assert!(check(vec![block("\u{00C9}milie Dubois")]).is_ok());
    }

    #[test]
    fn a_model_lines_label_is_short() {
        let block = |label: &str| Block::ModelText {
            receipt: ReceiptId(Id::new()),
            source: "your mail".into(),
            completeness: Completeness::MayBeIncomplete,
            lines: vec![ModelLine::new(label, "access")],
        };
        assert!(check(vec![block("Ruben Osei, you're waiting for")]).is_ok());
        assert!(check(vec![block(&"x".repeat(MAX_MODEL_LABEL + 1))]).is_err());
    }

    #[test]
    fn model_lines_are_whole_lines_of_the_answer_in_order() {
        let answer =
            "Ruben Osei: access to staging, by Thursday\n- the legal changes\nRuben is not waiting";
        assert!(lines_from_answer(
            answer,
            ["access to staging, by Thursday", "the legal changes"]
        ));
        assert!(lines_from_answer(answer, ["Ruben is not waiting"]));
        // Out of order, picked out of a line, or empty: no.
        assert!(!lines_from_answer(
            answer,
            ["the legal changes", "access to staging, by Thursday"]
        ));
        assert!(!lines_from_answer(answer, ["Ruben is"]));
        assert!(!lines_from_answer(answer, ["waiting"]));
        assert!(!lines_from_answer(answer, [""]));
    }
}
