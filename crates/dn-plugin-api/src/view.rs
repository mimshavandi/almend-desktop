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
    /// own note under it, which the add-on can't turn off.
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

fn too_long(what: &str, s: &str, max: usize) -> Result<(), PluginError> {
    if chars(s) > max {
        return Err(PluginError::invalid(format!(
            "{what} is longer than {max} characters"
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
    /// [`MAX_BLOCKS`] blocks and [`MAX_DEPTH`] levels, the text limits, and actions naming
    /// only its own tools, views and settings, with verb arguments in their form. A
    /// document that fails is not drawn at all.
    pub fn validate(&self, known: Known<'_>) -> Result<(), PluginError> {
        let mut count = 0;
        check_blocks(&self.blocks, 1, &mut count, known)
    }
}

fn check_blocks(
    blocks: &[Block],
    depth: usize,
    count: &mut usize,
    known: Known<'_>,
) -> Result<(), PluginError> {
    if blocks.is_empty() {
        return Ok(());
    }
    if depth > MAX_DEPTH {
        return Err(PluginError::invalid(format!(
            "A view nests blocks more than {MAX_DEPTH} levels deep"
        )));
    }
    for b in blocks {
        *count += 1;
        if *count > MAX_BLOCKS {
            return Err(PluginError::invalid(format!(
                "A view has more than {MAX_BLOCKS} blocks"
            )));
        }
        check_block(b, depth, count, known)?;
    }
    Ok(())
}

fn check_block(
    b: &Block,
    depth: usize,
    count: &mut usize,
    known: Known<'_>,
) -> Result<(), PluginError> {
    match b {
        Block::Heading { text } | Block::Text { text } => too_long("A text block", text, MAX_TEXT),
        Block::Notice { text, actions, .. } => {
            too_long("A notice", text, MAX_TEXT)?;
            if actions.len() > MAX_NOTICE_ACTIONS {
                return Err(PluginError::invalid(format!(
                    "A notice has more than {MAX_NOTICE_ACTIONS} actions"
                )));
            }
            actions.iter().try_for_each(|a| check_action(a, known))
        }
        Block::KeyValue { entries } => entries.iter().try_for_each(|e| {
            too_long("A key", &e.key, MAX_TEXT)?;
            too_long("A value", &e.value, MAX_TEXT)
        }),
        Block::Items { items } => items.iter().try_for_each(|i| {
            too_long("An item title", &i.title, MAX_TEXT)?;
            for t in [&i.subtitle, &i.reason].into_iter().flatten() {
                too_long("An item's text", t, MAX_TEXT)?;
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
                too_long("A badge", badge, MAX_BADGE_CHARS)?;
            }
            if i.actions.len() > MAX_ITEM_ACTIONS {
                return Err(PluginError::invalid(format!(
                    "An item has more than {MAX_ITEM_ACTIONS} actions"
                )));
            }
            i.actions.iter().try_for_each(|a| check_action(a, known))
        }),
        Block::Draft {
            fields,
            body,
            previous_body,
        } => {
            fields.iter().try_for_each(|e| {
                too_long("A draft field", &e.key, MAX_TEXT)?;
                too_long("A draft field", &e.value, MAX_TEXT)
            })?;
            too_long("A draft body", body, MAX_DRAFT_BODY)?;
            previous_body
                .iter()
                .try_for_each(|p| too_long("An earlier draft body", p, MAX_DRAFT_BODY))
        }
        Block::Empty { title, text } => {
            too_long("An empty state's title", title, MAX_TEXT)?;
            text.iter()
                .try_for_each(|t| too_long("An empty state's text", t, MAX_TEXT))
        }
        Block::Section {
            title,
            subtitle,
            blocks,
        } => {
            if title.trim().is_empty() {
                return Err(PluginError::invalid("A section needs a title"));
            }
            too_long("A section title", title, MAX_SECTION_TITLE)?;
            subtitle
                .iter()
                .try_for_each(|s| too_long("A section subtitle", s, MAX_SECTION_SUBTITLE))?;
            check_blocks(blocks, depth + 1, count, known)
        }
        Block::ModelText { source, lines, .. } => {
            if source.trim().is_empty() {
                return Err(PluginError::invalid(
                    "Model text needs a source (\"your mail\")",
                ));
            }
            too_long("A model text source", source, MAX_SOURCE_CHARS)?;
            if lines.is_empty() || lines.len() > MAX_MODEL_LINES {
                return Err(PluginError::invalid(format!(
                    "Model text has 1 to {MAX_MODEL_LINES} lines"
                )));
            }
            lines.iter().try_for_each(|l| {
                too_long("A model text label", &l.label, MAX_TEXT)?;
                too_long("A model text line", &l.text, MAX_MODEL_LINE_CHARS)
            })
        }
        Block::Loading { label, size } => {
            if label.trim().is_empty() {
                return Err(PluginError::invalid("A loading block needs a label"));
            }
            too_long("A loading label", label, MAX_TEXT)?;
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

fn check_action(a: &Action, known: Known<'_>) -> Result<(), PluginError> {
    match a {
        Action::Tool { tool, label, .. } => {
            check_name("tool name", tool)?;
            if !known.tools.contains(&tool.as_str()) {
                return Err(PluginError::invalid(format!(
                    "An action names the tool `{tool}`, which this add-on doesn't have"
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
    too_long("An action's label", label, MAX_ACTION_LABEL)
}

/// A verb's arguments in their form (§10.4). The host also checks, before drawing and on
/// press, what only it knows: that the add-on may call the server, and that the server's
/// Connect entry has a thread address template.
pub fn check_verb(verb: &HostVerb, known: Known<'_>) -> Result<(), PluginError> {
    match verb {
        HostVerb::OpenMailThread { server, thread } => {
            if server.is_empty() || server.len() > 128 {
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
            too_long("open_addon_setting's label", label, MAX_SETTING_LABEL)
        }
        // Drawn as "Update Demios to use this".
        HostVerb::Unsupported => Ok(()),
    }
}
