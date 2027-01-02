//! Model-facing protocol (ADR-0004): the three artifact tools, turning tool calls into
//! [`ArtifactOp`]s and tool results.

use crate::error::{ArtifactError, Result};
use crate::store::{Applied, ArtifactStore, OpContext, check_content, check_title};
use dn_core::Id;
use dn_core::artifact::{
    ArtifactCapability, ArtifactFile, ArtifactOp, ArtifactType, ArtifactVersion, FileBody,
};
use dn_core::chat::{ToolCall, ToolSpec};
use serde_json::{Value, json};

pub const TOOL_CREATE: &str = "artifact_create";
pub const TOOL_UPDATE: &str = "artifact_update";
pub const TOOL_REWRITE: &str = "artifact_rewrite";
pub const TOOL_GUIDE: &str = "artifact_guide";
pub const TOOL_VIEW: &str = "artifact_view";

/// The guide `artifact_guide` serves from this crate: the shape of a `doc` artifact. Other
/// guides are skills, `artifact-*` (ADR-0024 Amendment C); this name is reserved.
pub const GUIDE_DOC: &str = "artifact-doc";
const GUIDE_DOC_LINE: &str = "a typed document: a report, letter, memo or article";

/// What `artifact_guide("artifact-doc")` returns.
pub const DOC_GUIDE: &str = r#"A `doc` artifact is a typed document (a report, letter, memo or article), given as JSON in the `doc` argument of artifact_create or artifact_rewrite. Give the whole document each time; artifact_update does not work on a doc.

{"schema":"almend.doc/1","lang":"en","title":"…","blocks":[…],"sources":[…]}

`lang` is a language tag (en, de, fa). `sources` is optional: {"id":"s1","title":"…","url":"https://…" (optional)}.

Blocks (each has a `type`; an `id` is optional, the host assigns ids):
- heading: {"type":"heading","level":1 to 4,"content":[inline…]}. The first heading is level 1 and a level never skips (1 then 3 is refused).
- paragraph: {"type":"paragraph","content":[inline…]}
- list: {"type":"list","ordered":false,"items":[[block…],…]} (items hold blocks; nest at most 3 deep)
- table: {"type":"table","header_rows":1,"columns":N,"rows":[[[inline…] per cell] per row]}. Every row has exactly `columns` cells and `header_rows` is at least 1; at most 200 rows and 30 columns.
- quote: {"type":"quote","content":[block…]}
- code: {"type":"code","language":"rust","text":"…"} (`language` is optional: 1 to 32 characters from a-z, 0-9 and + # . _ -)
- callout: {"type":"callout","kind":"info"|"warning","content":[block…]}
- divider and page_break: {"type":"divider"}
- image: not available to write yet (no picture can be attached from here).

Inline runs: {"type":"text","text":"…","marks":[…]} with marks {"type":"bold"}, {"type":"italic"}, {"type":"code"} or {"type":"link","href":"https://…"} (https, http or mailto with one address only; link text says where it goes, not the address itself; at most 8 marks per run); and {"type":"citation","source":"s1"} naming a source id.

Text is plain text, never HTML or Markdown, without control characters; a text field holds at most 100,000 characters and blocks nest at most 6 deep. The host refuses a document that breaks a rule and names the field and the rule, never your text; fix that field and send the whole document again."#;

/// The guide for a `slides` artifact, served from this crate like [`GUIDE_DOC`] (ADR-0024
/// Amendment G, G.8); this name is reserved too.
pub const GUIDE_SLIDES: &str = "artifact-slides";
const GUIDE_SLIDES_LINE: &str = "a slide deck: a pitch, talk, lesson or update";

/// What `artifact_guide("artifact-slides")` returns.
pub const SLIDES_GUIDE: &str = r#"A `slides` artifact is a slide deck (a pitch, talk, lesson or update), given as JSON in the `deck` argument of artifact_create or artifact_rewrite. Give the whole deck each time; artifact_update does not work on a deck. Never write a deck as a react or html page.

{"schema":"almend.slides/1","lang":"en","title":"…","theme":"paper","slides":[…]}

`theme`: paper, ink, editorial, forest, signal, mist, ledger, bloom, midnight, terminal, clear (large type) or plum. Each slide has a `layout` (left out, it is read from the fields), an optional `id` (letters, digits, - or _), optional `notes` (what is said aloud) and only its layout's fields; there is no `body`. The result lists what was read another way:
- title, section, closing: title, subtitle?
- content: title and bullets, or a table, or a chart, or bullets with a chart
- two-columns: title, left and right {"heading"?, "bullets"}; comparison: the same with both headings
- image-left, image-right: not available to write yet (no picture can be attached from here)
- big-number: value ("€4.1B"), label, source?
- quote: quote, by?
- agenda: title, items (up to 8)
- title-only: title?
Example: "slides":[{"layout":"title","title":"How LLMs work"},{"layout":"content","title":"They predict the next word","bullets":["They read a great deal of text","They learn which words follow which"]}]

A bullet is text or {"text","sub":[1 to 3 texts]}. A table: {"header_rows":1,"rows":[["…"]]} (up to 8 rows, 6 columns). A chart: {"type":"bar"|"line"|"pie","title"?,"alt","categories":[…],"series":[{"name","values":[numbers]}]}; scatter has "points":[[x,y]] and no categories; a pie has one series.

Write well: one idea per slide; a title that makes the point ("Revenue grows 3× a year", not "Revenue"); at most 6 bullets (4 beside a chart) and about 40 words; a chart rather than a table of numbers; details in notes. Text is plain, never HTML or Markdown. The host refuses a deck that breaks a rule and names the slide, field and rule, never your text; fix it and send the whole deck again."#;

/// The guide for a `sheet` artifact, served from this crate like [`GUIDE_DOC`] (ADR-0024
/// Amendment A, A.2); this name is reserved too.
pub const GUIDE_SHEET: &str = "artifact-sheet";
const GUIDE_SHEET_LINE: &str = "a spreadsheet: tables, budgets and trackers with formulas";

/// What `artifact_guide("artifact-sheet")` returns.
pub const SHEET_GUIDE: &str = r#"A `sheet` artifact is a spreadsheet (a budget, tracker or table with formulas), given as JSON in the `sheet` argument of artifact_create or artifact_rewrite. Give the whole sheet each time; artifact_update does not work on a sheet. Never write a spreadsheet as a react or html page.

{"lang":"en","title":"…","currency":"EUR","sheets":[{"name":"Budget","rows":[…]}]}

`currency` is optional (EUR, USD…). A tab has a `name` (up to 31 characters) and `rows`: a list of rows, column A first, each a list of values. A value is a number, text, true, false, null (an empty cell) or an object:
- {"f":"SUM(B2:B5)"}: a formula, without the leading `=`. It may use cells (B2), ranges (B2:B5), other tabs (Budget!B2 or 'My tab'!B2) and ordinary functions (SUM, AVERAGE, MIN, MAX, IF, SUMIF, COUNTIF, VLOOKUP, ROUND…). References must stay inside the filled rows and columns of their tab; a formula never depends on itself.
- {"date":"2027-01-31"}: a date.
- {"v":12.5,"format":"currency"}: a number with a format; `format` also goes with `f` and `date`: number, integer, currency, percent, date, text, or an Excel code such as "0.00".
Text is always text, even with a leading =.

Optional per tab: `columns` ([{"width":20,"format":…}], column A first), `freeze` ({"rows":1}) and `styles` (row number to title, note, header, section or total: {"1":"header","5":"total"}).

Example: {"lang":"en","title":"Expenses","currency":"EUR","sheets":[{"name":"Expenses","styles":{"1":"header","4":"total"},"freeze":{"rows":1},"rows":[["Item","Jan","Feb","Total"],["Rent",{"v":900,"format":"currency"},{"v":900,"format":"currency"},{"f":"SUM(B2:C2)","format":"currency"}],["Food",{"v":310,"format":"currency"},{"v":295,"format":"currency"},{"f":"SUM(B3:C3)","format":"currency"}],["Total",{"f":"SUM(B2:B3)","format":"currency"},{"f":"SUM(C2:C3)","format":"currency"},{"f":"SUM(D2:D3)","format":"currency"}]]}]}

Put example data in cells and make totals formulas, never typed numbers. The host refuses a sheet that breaks a rule and names the tab, cell and rule, never your text; fix it and send the whole sheet again."#;

/// The guides this crate serves (name, text), whose names no skill may take.
pub const BUILTIN_GUIDES: [(&str, &str); 3] = [
    (GUIDE_DOC, DOC_GUIDE),
    (GUIDE_SLIDES, SLIDES_GUIDE),
    (GUIDE_SHEET, SHEET_GUIDE),
];

/// The text of a guide this crate serves, or `None` when `name` isn't one of them.
pub fn builtin_guide(name: &str) -> Option<&'static str> {
    BUILTIN_GUIDES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, text)| *text)
}

/// The `artifact_guide` tool, listing `extra` guides (name, one line) after the built-in ones.
pub fn guide_spec(extra: &[(String, String)]) -> ToolSpec {
    let mut list = format!(
        "- {GUIDE_DOC}: {GUIDE_DOC_LINE}\n- {GUIDE_SLIDES}: {GUIDE_SLIDES_LINE}\n- {GUIDE_SHEET}: {GUIDE_SHEET_LINE}"
    );
    for (name, line) in extra {
        list.push_str(&format!("\n- {name}: {line}"));
    }
    ToolSpec {
        name: TOOL_GUIDE.into(),
        description: format!(
            "Read a guide before writing an artifact it covers. Give its `name`; the guide \
             comes back as text. Guides:\n{list}"
        ),
        input_schema: json!({
            "type": "object",
            "properties": {
                "name": { "type": "string", "description": "The guide's name, from the list." }
            },
            "required": ["name"],
            "additionalProperties": false
        }),
    }
}

/// Type names the tools accept (`type` field).
pub const TYPE_NAMES: [&str; 9] = [
    "html", "react", "svg", "mermaid", "markdown", "code", "doc", "slides", "sheet",
];

/// The libraries a React artifact may import (ADR-0024 §3): the bare names of the sandbox's
/// library set, `LIBS` in ui/artifact-sandbox/scripts/libs.mjs. Change both together.
pub const ARTIFACT_LIBRARIES: [&str; 14] = [
    "react",
    "react/jsx-runtime",
    "react-dom",
    "react-dom/client",
    "recharts",
    "lucide-react",
    "d3",
    "three",
    "papaparse",
    "xlsx",
    "mathjs",
    "date-fns",
    "tailwindcss",
    "@almend/ui",
];

const ARTIFACT_CREATE_DESCRIPTION: &str = "Create an artifact: a self-contained document shown \
    next to the chat (web page, React component, SVG, Mermaid diagram, Markdown document or code \
    file). Use it only when the person asks you to make something to keep or use: a page, an app, a \
    document, a drawing (\"can you make me a timer?\" is that request). So is asking you to \
    write, draft or jot down a note, letter, report or plan to keep or send. A question gets an \
    answer in text, and no artifact: \"can you build small apps?\" or \"what can you make?\" asks \
    what you can do, so say yes and offer; \"what is...\", \"how do I...\" and \"give me a list \
    of...\" are answered in the reply, unless the person asks for it as a document. \
    Never name this tool to the person. After it succeeds the page is already shown to them: \
    reply in one or two sentences, and do not repeat its content or link to it. \
    When the person asks for a file to download (a CSV, an Excel file), use file_create when it \
    is offered, never a page that builds the file. \
    You cannot make images or photos: say so, and offer a drawing (svg) only where one fits. For anything interactive, make a `react` artifact written in TypeScript (TSX): one \
    file that `export default`s a component. Use `html` only for a simple, mostly static page. \
    A page is interactive and remembers by default: a list has real checkboxes and a tracker keeps \
    its entries, so ask for `storage` and save what the person changes (a page that only looks like a \
    list is not finished). A page that only shows something to read or print (a plan, a report, a \
    list for the person to copy) asks for no `capabilities`, and only `html` and `react` artifacts \
    can ask for any. \
    Artifacts run in a sandbox without network access, so inline all data, CSS and other code. \
    A React artifact may import only these libraries, which are bundled offline: react, \
    react-dom, recharts (charts), lucide-react (icons), d3, three (3D), papaparse (reading CSV), xlsx \
    (SheetJS, reading spreadsheets), mathjs and date-fns. For Tailwind CSS classes, add `import \"tailwindcss\";`. \
    Import only these; any other import is not supported. A larger React app can be several files: give `files` instead of \
    `content`, with `index.tsx` (the entry) plus other modules, imported by relative path \
    (`./chart`), `.css`, data files (`.json`, `.csv` or `.txt`, or any text file with `?raw`) \
    and images or fonts in Base64. A React artifact that should remember things between visits \
    asks for `capabilities: [\"storage\"]` and uses `window.almend.storage` (`get(key)`, \
    `set(key, value)`, `delete(key)`, `keys()`; values are strings, so use JSON; up to 5 MB; each call returns a promise, so `await` it). Never use `localStorage`, `sessionStorage`, `indexedDB` or `document.cookie`: they fail in the sandbox and a page that names one is refused. \
    One call carries at most 24,000 characters in all; a larger page is made as several files, written one per call. \
    An artifact that should ask the person's own AI model questions asks for \
    `capabilities: [\"model\"]` and uses `await window.almend.model.complete(messages, { max_tokens })`, \
    where `messages` is a list of `{ role: \"user\" | \"assistant\", content }` ending with a user \
    turn, and the answer is `{ text }` (plain text: show it as text; it can be wrong or incomplete). \
    There is a daily limit of 50 calls or 50,000 tokens, and no tools or other models. \
    An artifact that should open or save a file asks for `capabilities: [\"files.open\"]` and \
    uses `await window.almend.files.open()` (the person picks the file; the answer is \
    `{ name, bytes }` with `bytes` a Uint8Array, up to 20 MB) or `capabilities: [\"files.save\"]` \
    and `await window.almend.files.save(name, bytes)` (`name` is a plain file name such as \
    `report.csv`; `bytes` a Uint8Array or a string; the person sees the name and size, then picks \
    where; the answer is `{ saved: true }` or `{ saved: false }` when they cancel). \
    The person decides whether to allow each capability, and each call can fail (`error.code` \
    `not_allowed`, `budget`, `unavailable`, `cancelled`), so the artifact must still work without it. \
    Use this only for a new, separate artifact. When the person asks for a change to one that \
    exists (a fix, a new feature, a second version), never create it again, not even under a \
    new name: call artifact_update with its id (artifact_view only for lines you have not \
    been shown). A slide deck, pitch, presentation or slides is never a react or html page: \
    make type `slides` with a `deck` (artifact_guide(\"artifact-slides\") gives its shape). \
    A spreadsheet, budget or table with formulas is never a react or html page: make type \
    `sheet` with a `sheet` (artifact_guide(\"artifact-sheet\") gives its shape). \
    Returns the artifact id.";

/// The `capabilities` the tools accept (ADR-0024 §4); later rollout steps add more.
pub const CAPABILITY_NAMES: [&str; 5] = ["storage", "model", "files.open", "files.save", "network"];

fn parse_capability(name: &str) -> Option<ArtifactCapability> {
    match name {
        "storage" => Some(ArtifactCapability::Storage),
        "model" => Some(ArtifactCapability::Model),
        "files.open" => Some(ArtifactCapability::FilesOpen),
        "files.save" => Some(ArtifactCapability::FilesSave),
        "network" => Some(ArtifactCapability::Network),
        _ => None,
    }
}

/// What an artifact id looks like (a UUID), so a grammar cannot write a made-up one.
const ARTIFACT_ID_PATTERN: &str =
    "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$";
const CAPABILITIES_DESCRIPTION: &str = "What the artifact asks to do beyond showing itself; the person allows each one or not. `storage`: remember things on this computer through `window.almend.storage` (5 MB). `model`: ask the person's own AI model questions through `window.almend.model.complete`, within a daily limit. `files.open` and `files.save`: open or save one file the person picks, through `window.almend.files`. `network`: fetch from named websites through `window.almend.fetch(url, init)`; the person allows each site (exact names, https only) and the page can reach no other.";
const DOC_DESCRIPTION: &str = "The document, as JSON of schema `almend.doc/1`. Call artifact_guide(\"artifact-doc\") for the shape. The host checks it and refuses a document that breaks a rule, naming the field and the rule.";
const SHEET_DESCRIPTION: &str = "The spreadsheet: {\"lang\", \"title\", \"currency\"?, \"sheets\": [{\"name\", \"rows\": [[value, ...], ...]}]}. A row is a list, column A first; a value is a number, text, true, false, null, or {\"f\": \"SUM(B2:B5)\"} (a formula, without the leading =), {\"date\": \"2027-01-31\"} or {\"v\": 12.5, \"format\": \"currency\"}. Call artifact_guide(\"artifact-sheet\") for the details. The host checks it and refuses a sheet that breaks a rule, naming the tab, the cell and the rule.";
const DECK_DESCRIPTION: &str = "The slide deck, as JSON of schema `almend.slides/1`. Each slide is {\"layout\": \"title\"|\"section\"|\"content\"|\"two-columns\"|\"comparison\"|\"big-number\"|\"quote\"|\"agenda\"|\"closing\"|\"title-only\", \"title\", \"bullets\": [..]} with only that layout's fields (there is no `body`). Call artifact_guide(\"artifact-slides\") for the fields of each layout. The host checks it and refuses a deck that breaks a rule, naming the slide, the field and the rule.";

/// The layouts a model may write: all but the two with a picture, which can't be attached from
/// a chat yet (the guide says so).
const WRITABLE_LAYOUTS: [&str; 10] = [
    "title",
    "section",
    "content",
    "two-columns",
    "comparison",
    "big-number",
    "quote",
    "agenda",
    "closing",
    "title-only",
];

/// The schema of a `deck` argument: the layouts as an enum and the fields each takes, so a
/// model that follows the schema writes a deck the host accepts. It lists every field a slide
/// may have and refuses any other, as the host does; which of them go with which layout is in
/// each slide's description. The host still checks every rule (lengths, counts), which a schema
/// can't carry. A test checks that the decks the host accepts conform to it.
pub(crate) fn deck_schema(description: &str) -> Value {
    let text = json!({ "type": "string" });
    let number = json!({ "type": "number" });
    let bullets = json!({ "type": "array", "items": { "anyOf": [
        { "type": "string" },
        { "type": "object", "additionalProperties": false,
          "properties": { "text": text, "sub": { "type": "array", "items": text } },
          "required": ["text"] }
    ] } });
    let column = json!({ "type": "object", "additionalProperties": false,
        "properties": { "heading": text, "bullets": bullets }, "required": ["bullets"] });
    let table = json!({ "type": "object", "additionalProperties": false,
        "properties": { "header_rows": { "type": "integer" },
            "rows": { "type": "array", "items": { "type": "array", "items": text } } },
        "required": ["header_rows", "rows"] });
    let series = json!({ "type": "object", "additionalProperties": false,
        "properties": { "name": text,
            "values": { "type": "array", "items": number },
            "points": { "type": "array", "items": { "type": "array", "items": number } } },
        "required": ["name"] });
    let chart = json!({ "type": "object", "additionalProperties": false,
        "description": "bar, line and pie take categories and series with values; scatter takes series with points and no categories.",
        "properties": {
            "type": { "type": "string", "enum": ["bar", "line", "pie", "scatter"] },
            "title": text, "alt": text,
            "categories": { "type": "array", "items": text },
            "series": { "type": "array", "items": series } },
        "required": ["type", "alt", "series"] });
    json!({
        "type": "object",
        "description": description,
        "additionalProperties": false,
        "properties": {
            "schema": { "const": "almend.slides/1" },
            "lang": text,
            "title": text,
            "theme": { "type": "string", "enum": crate::slides::THEMES },
            "slides": { "type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "description": "One slide: `layout` and only that layout's fields. title, section, closing: title, subtitle. content: title and one of bullets, table, chart. two-columns, comparison: title, left, right (comparison: both with a heading). big-number: value, label, source. quote: quote, by. agenda: title, items. title-only: title. Every layout may have notes. There is no `body`.",
                "properties": {
                    "layout": { "type": "string", "enum": WRITABLE_LAYOUTS },
                    "id": text, "title": text, "subtitle": text, "notes": text,
                    "bullets": bullets, "left": column, "right": column,
                    "value": text, "label": text, "source": text,
                    "quote": text, "by": text,
                    "items": { "type": "array", "items": text },
                    "table": table, "chart": chart
                },
                "required": ["layout"]
            } }
        },
        "required": ["schema", "lang", "title", "theme", "slides"]
    })
}

/// The schema of a `sheet` argument (the rows form a model writes, `sheet::from_rows`). The host
/// still checks every rule (formulas, references, counts), which a schema can't carry.
pub(crate) fn sheet_schema(description: &str) -> Value {
    let text = json!({ "type": "string" });
    let format = json!({ "type": "string", "description": "number, integer, currency, percent, date, text or an Excel format code." });
    let value = json!({ "anyOf": [
        { "type": "number" },
        { "type": "string" },
        { "type": "boolean" },
        { "type": "null" },
        { "type": "object", "additionalProperties": false,
          "description": "Exactly one of `f` (a formula without the leading =), `date` or `v`; `format` goes with a number, a date or a formula.",
          "properties": {
              "f": text, "date": text,
              "v": { "anyOf": [{ "type": "number" }, { "type": "string" }, { "type": "boolean" }] },
              "format": format } }
    ] });
    let style =
        json!({ "type": "string", "enum": ["title", "note", "header", "section", "total"] });
    json!({
        "type": "object",
        "description": description,
        "additionalProperties": false,
        "properties": {
            "lang": text,
            "title": text,
            "currency": { "type": "string", "description": "A three-letter ISO 4217 code such as EUR." },
            "sheets": { "type": "array", "items": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "name": text,
                    "rows": { "type": "array", "description": "Rows, the first is row 1; each row lists its values, column A first.",
                        "items": { "type": "array", "items": value } },
                    "columns": { "type": "array", "items": { "type": "object", "additionalProperties": false,
                        "properties": { "width": { "type": "number" }, "format": format } } },
                    "freeze": { "type": "object", "additionalProperties": false,
                        "properties": { "rows": { "type": "integer" }, "columns": { "type": "integer" } } },
                    "styles": { "type": "object", "description": "A row number to a style, e.g. {\"1\": \"header\"}.",
                        "additionalProperties": style }
                },
                "required": ["name", "rows"]
            } }
        },
        "required": ["lang", "title", "sheets"]
    })
}

fn capabilities_schema(description: &str) -> Value {
    json!({
        "type": "array",
        "description": description,
        "items": { "type": "string", "enum": CAPABILITY_NAMES }
    })
}

fn files_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "description": "A React artifact of several files, instead of `content`: `index.tsx` and the files it imports (at most 64, 5 MB in all). Paths are relative, using letters, digits, `.`, `-`, `_` and `/`.",
        "items": {
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "e.g. `index.tsx`, `components/chart.tsx`, `data/sales.csv`, `img/logo.png`." },
                "content": { "type": "string", "description": "The file's text, or its Base64 for an image or font." },
                "encoding": { "type": "string", "enum": ["text", "base64"], "description": "`base64` for .png, .jpg, .jpeg, .gif, .webp and .woff2; `text` (the default) otherwise." }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        }
    })
}

/// `artifact_create`: one `oneOf` form per valid shape, each requiring its payload, so a
/// constrained local model cannot write a call with no content (the grammar is built from this
/// schema). llama.cpp writes keys alphabetically, so the payload (`content`, `doc` or
/// `files`) is written before `title` and `type`: a call cut short fails visibly. The top level also lists every property and the always-required ones, because
/// remote providers refuse a top-level `oneOf`: the provider adapters (`dn-providers`, `flat_schema`) drop the `oneOf` for them
/// and the host's own check (`missing_fields`) still catches an absent payload.
/// The schema without its `description` texts, for the `oneOf` forms: the top level carries them
/// once, and a local model's prompt would otherwise read each one five times.
fn bare(mut v: Value) -> Value {
    match &mut v {
        Value::Object(m) => {
            m.remove("description");
            m.values_mut().for_each(|x| *x = bare(std::mem::take(x)));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| *x = bare(std::mem::take(x))),
        _ => {}
    }
    v
}

fn create_schema() -> Value {
    let title = json!({ "type": "string", "minLength": 1, "description": "A short name for the person to read, such as \"Pomodoro timer\". Never a tool name like artifact_create." });
    let content = json!({ "type": "string", "minLength": 1, "description": "Full content of the artifact (one file)." });
    let language = json!({ "type": "string", "minLength": 1, "description": "Programming language, required when type is `code` (e.g. `python`)." });
    let caps = || capabilities_schema(CAPABILITIES_DESCRIPTION);
    let single: Vec<&str> = TYPE_NAMES
        .iter()
        .copied()
        .filter(|t| !matches!(*t, "doc" | "slides" | "sheet" | "code"))
        .collect();
    let all_types =
        json!({ "type": "string", "enum": TYPE_NAMES, "description": "Kind of artifact." });
    json!({
        "type": "object",
        "properties": {
            "type": all_types,
            "title": title,
            "content": content,
            "doc": { "type": "object", "description": format!("For type `doc` instead of `content`: {DOC_DESCRIPTION}") },
            "deck": deck_schema(&format!("For type `slides` instead of `content`: {DECK_DESCRIPTION}")),
            "sheet": sheet_schema(&format!("For type `sheet` instead of `content`: {SHEET_DESCRIPTION}")),
            "files": files_schema(),
            "language": language,
            "capabilities": caps()
        },
        "required": ["type", "title"],
        "additionalProperties": false,
        "oneOf": bare(json!([
            {
                "description": "One file of html, react, svg, mermaid or markdown.",
                "type": "object",
                "properties": { "type": { "type": "string", "enum": single }, "title": title, "content": content, "capabilities": caps() },
                "required": ["type", "title", "content"],
                "additionalProperties": false
            },
            {
                "description": "A code file.",
                "type": "object",
                "properties": { "type": { "const": "code" }, "title": title, "content": content, "language": language, "capabilities": caps() },
                "required": ["type", "title", "content", "language"],
                "additionalProperties": false
            },
            {
                "description": "A React artifact of several files.",
                "type": "object",
                "properties": { "type": { "const": "react" }, "title": title, "files": files_schema(), "capabilities": caps() },
                "required": ["type", "title", "files"],
                "additionalProperties": false
            },
            {
                "description": "A document.",
                "type": "object",
                "properties": { "type": { "const": "doc" }, "title": title, "doc": { "type": "object", "description": DOC_DESCRIPTION }, "capabilities": caps() },
                "required": ["type", "title", "doc"],
                "additionalProperties": false
            },
            {
                "description": "A slide deck.",
                "type": "object",
                "properties": { "type": { "const": "slides" }, "title": title, "deck": deck_schema(DECK_DESCRIPTION), "capabilities": caps() },
                "required": ["type", "title", "deck"],
                "additionalProperties": false
            },
            {
                "description": "A spreadsheet.",
                "type": "object",
                "properties": { "type": { "const": "sheet" }, "title": title, "sheet": sheet_schema(SHEET_DESCRIPTION), "capabilities": caps() },
                "required": ["type", "title", "sheet"],
                "additionalProperties": false
            }
        ]))
    })
}

/// `artifact_rewrite`: the new text (`content`), a document (`doc`) or a deck (`deck`), never
/// none.
fn rewrite_schema() -> Value {
    let id = json!({ "type": "string", "pattern": ARTIFACT_ID_PATTERN, "description": "Artifact id returned by artifact_create." });
    let path = json!({ "type": "string", "description": "The file to replace or add, for an artifact of several files." });
    let content = json!({ "type": "string", "minLength": 1, "description": "New full content." });
    let caps_desc = "What the new version asks to do (leave it out to keep what the last version asked for) beyond showing itself; the person allows each one or not. `storage`: remember things on this computer through `window.almend.storage` (5 MB). `model`: ask the person's own AI model questions through `window.almend.model.complete`, within a daily limit. `files.open` and `files.save`: open or save one file the person picks, through `window.almend.files`. `network`: fetch from named websites through `window.almend.fetch(url, init)`; the person allows each site (exact names, https only) and the page can reach no other.";
    let caps = || capabilities_schema(caps_desc);
    json!({
        "type": "object",
        "properties": {
            "id": id,
            "content": content,
            "doc": { "type": "object", "description": format!("For a `doc` artifact instead of `content`: {DOC_DESCRIPTION}") },
            "deck": deck_schema(&format!("For a `slides` artifact instead of `content`: {DECK_DESCRIPTION}")),
            "sheet": sheet_schema(&format!("For a `sheet` artifact instead of `content`: {SHEET_DESCRIPTION}")),
            "path": path,
            "capabilities": caps()
        },
        "required": ["id"],
        "additionalProperties": false,
        "oneOf": bare(json!([
            {
                "type": "object",
                "properties": { "id": id, "content": content, "path": path, "capabilities": caps() },
                "required": ["id", "content"],
                "additionalProperties": false
            },
            {
                "type": "object",
                "properties": { "id": id, "doc": { "type": "object", "description": DOC_DESCRIPTION }, "capabilities": caps() },
                "required": ["id", "doc"],
                "additionalProperties": false
            },
            {
                "type": "object",
                "properties": { "id": id, "deck": deck_schema(DECK_DESCRIPTION), "capabilities": caps() },
                "required": ["id", "deck"],
                "additionalProperties": false
            },
            {
                "type": "object",
                "properties": { "id": id, "sheet": sheet_schema(SHEET_DESCRIPTION), "capabilities": caps() },
                "required": ["id", "sheet"],
                "additionalProperties": false
            }
        ]))
    })
}

const DESIGN_DESCRIPTION: &str = "For `html` and `react`: the page's design, as a short DESIGN.md (ADR-0040): `---`, then name, colors (primary, on-primary, background, surface, text, muted, border, danger, success, warning as #rrggbb), typography (headline and body fontFamily: sans, serif or mono), rounded (sm, md, lg), spacing (density: compact, default or roomy), then `---`, then a short `## Overview`. At most 4,096 characters. Colours must be readable (4.5:1). Or start from a preset: calm, warm, forest or graphite.";

/// Put a `design` property next to every `capabilities` one, in the schema's own forms.
fn add_design(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if let Some(Value::Object(props)) = m.get_mut("properties")
                && props.contains_key("capabilities")
            {
                props.insert(
                    "design".into(),
                    json!({ "type": "string", "minLength": 1, "description": DESIGN_DESCRIPTION }),
                );
            }
            m.values_mut().for_each(add_design);
        }
        Value::Array(a) => a.iter_mut().for_each(add_design),
        _ => {}
    }
}

/// [`tool_specs`] with the `design` argument on `artifact_create` and `artifact_rewrite`
/// (ADR-0040). Off by default: the app calls [`tool_specs`] until the design flow is turned on.
pub fn tool_specs_with_design() -> Vec<ToolSpec> {
    let mut specs = tool_specs();
    for s in &mut specs {
        if s.name == TOOL_CREATE || s.name == TOOL_REWRITE {
            add_design(&mut s.input_schema);
        }
    }
    specs
}

/// `artifact_view`: read the latest version with line numbers, so an edit can copy what is
/// there. Read-only; the capability is `artifact.view`.
pub fn view_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_VIEW.into(),
        description:
            "Read lines of an artifact's latest version, with line numbers: for lines you \
            have not been shown in this chat. \
            Shows up to 200 lines at a time; the answer says where to continue (`start`). For an \
            artifact of several files, it lists them until you give the `path` of one. Changes \
            nothing."
                .into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "id": { "type": "string", "pattern": ARTIFACT_ID_PATTERN, "description": "Artifact id returned by artifact_create." },
                "path": { "type": "string", "description": "The file to read, for an artifact of several files." },
                "start": { "type": "integer", "minimum": 1, "description": "First line to show (default 1)." },
                "end": { "type": "integer", "minimum": 1, "description": "Last line to show (at most 200 lines from start)." }
            },
            "required": ["id"],
            "additionalProperties": false
        }),
    }
}

/// The artifact id a call names, if it is one (for the host's own bookkeeping).
pub fn call_artifact_id(call: &ToolCall) -> Option<Id> {
    let raw = call.arguments.get("id")?.as_str()?;
    uuid::Uuid::parse_str(raw.trim()).ok().map(Id)
}

/// What the model has been shown by `artifact_view` in one turn, by artifact, file and version:
/// a view of lines it already has, of a version that has not changed since, is answered with a
/// pointer to those lines instead of the same text again. A view of lines it has not seen, or of
/// a later version, is always answered (a re-read after an edit is not a repeat). Kept per run: a
/// run starts empty (the app builds a new one for each run, and the history's old sources are left
/// out before the run starts), so an answer never points at text that is no longer in context.
#[derive(Debug, Default)]
pub struct ViewLedger {
    turn: Option<Id>,
    seen: std::collections::HashMap<(Id, Option<String>), SeenLines>,
}

/// The version of a source and the 1-based line spans of it the model has been shown.
type SeenLines = (u32, Vec<(usize, usize)>);

impl ViewLedger {
    /// Whether `first..=last` of this version is inside what was shown; records it when not.
    fn covered(&mut self, turn: Option<Id>, id: Id, span: &crate::store::ViewSpan) -> bool {
        if self.turn != turn {
            self.turn = turn;
            self.seen.clear();
        }
        let entry = self
            .seen
            .entry((id, span.path.clone()))
            .or_insert((span.version, Vec::new()));
        if entry.0 != span.version {
            *entry = (span.version, Vec::new());
        }
        let mut next = span.first;
        let mut ranges = entry.1.clone();
        ranges.sort_unstable();
        for (a, b) in &ranges {
            if *a <= next && *b >= next {
                next = b + 1;
            }
        }
        if next > span.last {
            return true;
        }
        entry.1.push((span.first, span.last));
        false
    }
}

/// [`execute_view`] that does not send the same lines of the same version twice in a turn:
/// the answer says the model already has them and to make the change.
pub fn execute_view_tracked(
    store: &ArtifactStore<'_>,
    conversation_id: Id,
    call: &ToolCall,
    turn: Option<Id>,
    ledger: &mut ViewLedger,
) -> Result<(String, dn_core::origin::Origins)> {
    let (text, origins, span) = view_with_span(store, conversation_id, call)?;
    if let Some(span) = span {
        let id = call_artifact_id(call).ok_or_else(|| ArtifactError::InvalidToolInput {
            tool: TOOL_VIEW.to_owned(),
            reason: "missing `id`".into(),
        })?;
        if ledger.covered(turn, id, &span) {
            return Ok((
                format!(
                    "You already have lines {}-{} of version {} above, and it has not changed \
                     since. Make the change now with artifact_update, copying `old_str` from \
                     those lines, or view lines you have not seen.",
                    span.first, span.last, span.version
                ),
                origins,
            ));
        }
    }
    Ok((text, origins))
}

/// What `artifact_view` answers for `call`: the text with line numbers. Errors are phrased for
/// the model.
pub fn execute_view(
    store: &ArtifactStore<'_>,
    conversation_id: Id,
    call: &ToolCall,
) -> Result<(String, dn_core::origin::Origins)> {
    view_with_span(store, conversation_id, call).map(|(text, origins, _)| (text, origins))
}

fn view_with_span(
    store: &ArtifactStore<'_>,
    conversation_id: Id,
    call: &ToolCall,
) -> Result<(
    String,
    dn_core::origin::Origins,
    Option<crate::store::ViewSpan>,
)> {
    let args = &call.arguments;
    let bad = |reason: String| ArtifactError::InvalidToolInput {
        tool: TOOL_VIEW.to_owned(),
        reason,
    };
    if !args.is_object() {
        return Err(bad("arguments must be a JSON object".into()));
    }
    let raw = match args.get("id") {
        Some(Value::String(s)) => s,
        Some(_) => return Err(bad("`id` must be a string".into())),
        None => {
            return Err(bad(format!(
                "missing `id`. Call {TOOL_VIEW} with {{\"id\": \"<artifact id>\"}}"
            )));
        }
    };
    let id = uuid::Uuid::parse_str(raw.trim()).map(Id).map_err(|_| {
        bad(format!(
            "`id` `{raw}` is not an artifact id returned by {TOOL_CREATE}"
        ))
    })?;
    let path = match args.get("path") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) => Some(p.as_str()),
        Some(_) => return Err(bad("`path` must be a string".into())),
    };
    let line = |name: &str| -> Result<Option<usize>> {
        match args.get(name) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => v
                .as_u64()
                .filter(|n| *n >= 1)
                .map(|n| Some(n as usize))
                .ok_or_else(|| bad(format!("`{name}` must be a whole number from 1"))),
        }
    };
    let (text, span) = store.view_span(conversation_id, id, path, line("start")?, line("end")?)?;
    // What the person or a run read into this version (and its title) comes with the text.
    Ok((text, store.view_origins(id)?, span))
}

/// Tool specs to expose to every model.
pub fn tool_specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: TOOL_CREATE.into(),
            description: ARTIFACT_CREATE_DESCRIPTION.into(),
            input_schema: create_schema(),
        },
        guide_spec(&[]),
        view_spec(),
        ToolSpec {
            name: TOOL_UPDATE.into(),
            description: "Change an existing artifact by replacing one piece of text. This is \
                how you change an artifact: use the lines you were already shown, or call \
                artifact_view for lines you have not seen, then replace the smallest part \
                that does the job. `old_str` is copied from those lines (without the line numbers) and must match one place only; \
                add a line or two around it if it would match twice. `new_str` is at most \
                24,000 characters. If the text is not found, the answer lists the nearest real \
                lines: copy them exactly. For an artifact of several files, give the `path` of \
                the file to edit."
                .into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "id": { "type": "string", "pattern": ARTIFACT_ID_PATTERN, "description": "Artifact id returned by artifact_create." },
                    "path": { "type": "string", "description": "The file to edit, for an artifact of several files." },
                    "old_str": { "type": "string", "minLength": 1, "description": "Exact text to replace (must occur once)." },
                    "new_str": { "type": "string", "description": "Replacement text (may be empty to delete)." }
                },
                "required": ["id", "old_str", "new_str"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: TOOL_REWRITE.into(),
            description: "Replace the whole content of an existing artifact with a new \
                version, at most 24,000 characters per call. Only for an artifact of up to 150 \
                lines, or after two artifact_update calls on it failed; a larger artifact is \
                changed with artifact_update (artifact_view for lines you have not seen). For an artifact of several \
                files, give the `path` of one text file to replace (a new path adds the file); \
                a larger page is written one file per call."
                .into(),
            input_schema: rewrite_schema(),
        },
    ]
}

pub fn is_artifact_tool(name: &str) -> bool {
    matches!(
        name,
        TOOL_CREATE | TOOL_UPDATE | TOOL_REWRITE | TOOL_GUIDE | TOOL_VIEW
    )
}

/// Map a `type` value (ours, a MIME type, or Claude's `application/vnd.ant.*`) to a type.
pub fn parse_artifact_type(ty: &str, language: Option<&str>) -> Option<ArtifactType> {
    let ty = ty.trim().to_ascii_lowercase();
    Some(match ty.as_str() {
        "html" | "text/html" => ArtifactType::Html,
        "react" | "jsx" | "tsx" | "application/vnd.ant.react" => ArtifactType::React,
        "svg" | "image/svg+xml" => ArtifactType::Svg,
        "mermaid" | "application/vnd.ant.mermaid" => ArtifactType::Mermaid,
        "markdown" | "md" | "text/markdown" => ArtifactType::Markdown,
        "doc" => ArtifactType::Doc,
        "slides" => ArtifactType::Slides,
        "sheet" => ArtifactType::Sheet,
        "code" | "application/vnd.ant.code" => ArtifactType::Code {
            language: language
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .unwrap_or("text")
                .to_owned(),
        },
        _ => return None,
    })
}

/// Turn a model tool call into an operation. Errors are phrased for the model.
pub fn op_from_tool_call(call: &ToolCall) -> Result<ArtifactOp> {
    let tool = call.name.as_str();
    let args = &call.arguments;
    let bad = |reason: String| ArtifactError::InvalidToolInput {
        tool: tool.to_owned(),
        reason,
    };
    let field = |name: &'static str| -> Result<String> {
        match args.get(name) {
            Some(Value::String(s)) => {
                check_content(name, s)?;
                Ok(s.clone())
            }
            Some(_) => Err(bad(format!("`{name}` must be a string"))),
            None => Err(bad(format!("missing `{name}`"))),
        }
    };
    let id = || -> Result<Id> {
        let raw = field("id")?;
        uuid::Uuid::parse_str(raw.trim()).map(Id).map_err(|_| {
            bad(format!(
                "`id` `{raw}` is not an artifact id returned by {TOOL_CREATE}"
            ))
        })
    };
    let capabilities = || -> Result<Option<Vec<ArtifactCapability>>> {
        match args.get("capabilities") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(list)) => list
                .iter()
                .map(|v| {
                    v.as_str().and_then(parse_capability).ok_or_else(|| {
                        bad(format!(
                            "unknown capability {v}; artifacts can ask for {}",
                            CAPABILITY_NAMES.join(", ")
                        ))
                    })
                })
                .collect::<Result<Vec<_>>>()
                .map(Some),
            Some(_) => Err(bad("`capabilities` must be an array of names".into())),
        }
    };
    let design = || -> Result<Option<String>> {
        match args.get("design") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(t)) => {
                check_content("design", t)?;
                Ok(Some(t.clone()))
            }
            Some(_) => Err(bad("`design` must be a string".into())),
        }
    };
    let path = || -> Result<Option<String>> {
        match args.get("path") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(p)) => Ok(Some(p.clone())),
            Some(_) => Err(bad("`path` must be a string".into())),
        }
    };
    if !args.is_object() {
        return Err(bad("arguments must be a JSON object".into()));
    }
    let missing = if matches!(tool, TOOL_CREATE | TOOL_UPDATE | TOOL_REWRITE) {
        missing_fields(tool, args)
    } else {
        Vec::new()
    };
    if !missing.is_empty() {
        let sent = sent_fields(args);
        return Err(bad(format!(
            "missing {}. {} You sent: {}.",
            missing.join(", "),
            expected_shape(tool),
            sent
        )));
    }
    match tool {
        TOOL_CREATE => {
            let ty = field("type")?;
            let language = args.get("language").and_then(Value::as_str);
            let artifact_type = parse_artifact_type(&ty, language).ok_or_else(|| {
                bad(format!(
                    "unknown type `{ty}`; use one of {}",
                    TYPE_NAMES.join(", ")
                ))
            })?;
            let title = field("title")?;
            if title.trim().is_empty() {
                return Err(bad("`title` must not be empty".into()));
            }
            if is_tool_name(title.trim()) {
                return Err(bad(format!(
                    "`title` is `{}`, which is a tool name. Give a short name for the person to read, such as \"Pomodoro timer\"",
                    title.trim()
                )));
            }
            check_title(title.trim())?;
            // An empty string is not content: a model that gives `files` often writes
            // `"content": ""` beside them. It means "none", and says nothing the other
            // argument contradicts, so it is read as absent.
            let content_arg = args
                .get("content")
                .filter(|c| c.as_str().is_none_or(|s| !s.is_empty()));
            let (content, files) = match (content_arg, args.get("files")) {
                _ if artifact_type == ArtifactType::Doc => {
                    (typed_arg(args, tool, "doc")?, Vec::new())
                }
                _ if artifact_type == ArtifactType::Slides => {
                    (typed_arg(args, tool, "deck")?, Vec::new())
                }
                _ if artifact_type == ArtifactType::Sheet => {
                    (typed_arg(args, tool, "sheet")?, Vec::new())
                }
                (Some(_), Some(_)) => {
                    return Err(bad("give either `content` or `files`, not both".into()));
                }
                (None, Some(f)) => {
                    let files = files_arg(f).map_err(bad)?;
                    if files.is_empty() {
                        return Err(bad("`files` must not be empty".into()));
                    }
                    (String::new(), files)
                }
                _ => (field("content")?, Vec::new()),
            };
            Ok(ArtifactOp::Create {
                artifact_type,
                title: title.trim().to_owned(),
                content,
                files,
                capabilities: capabilities()?.unwrap_or_default(),
                design: design()?,
            })
        }
        TOOL_UPDATE => Ok(ArtifactOp::Update {
            id: id()?,
            path: path()?,
            old_str: field("old_str")?,
            new_str: field("new_str")?,
        }),
        TOOL_REWRITE => Ok(ArtifactOp::Rewrite {
            id: id()?,
            path: path()?,
            content: if args.get("doc").is_some() {
                typed_arg(args, tool, "doc")?
            } else if args.get("deck").is_some() {
                typed_arg(args, tool, "deck")?
            } else if args.get("sheet").is_some() {
                typed_arg(args, tool, "sheet")?
            } else {
                field("content")?
            },
            capabilities: capabilities()?,
            design: design()?,
        }),
        other => Err(ArtifactError::UnknownTool(other.to_owned())),
    }
}

/// Whether `t` is, as a whole, the name of one of our tools (the guide included).
fn is_tool_name(t: &str) -> bool {
    tool_specs().iter().any(|s| s.name.eq_ignore_ascii_case(t))
}

const MAX_SENT_KEYS: usize = 8;
const MAX_KEY_CHARS: usize = 40;

/// The names of the fields a call sent, for the error the model reads. The names are the model's
/// own text, so they are cut and cleaned: at most 8 of them, 40 characters each, and only
/// letters, digits, `_` and `-` (anything else shows as `?`).
fn sent_fields(args: &Value) -> String {
    let keys: Vec<&String> = args
        .as_object()
        .map(|o| o.keys().collect())
        .unwrap_or_default();
    if keys.is_empty() {
        return "no fields".into();
    }
    let mut shown: Vec<String> = keys
        .iter()
        .take(MAX_SENT_KEYS)
        .map(|k| {
            let clean: String = k
                .chars()
                .take(MAX_KEY_CHARS)
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                        c
                    } else {
                        '?'
                    }
                })
                .collect();
            let cut = if k.chars().count() > MAX_KEY_CHARS {
                "…"
            } else {
                ""
            };
            format!("`{clean}{cut}`")
        })
        .collect();
    if keys.len() > MAX_SENT_KEYS {
        shown.push(format!("and {} more", keys.len() - MAX_SENT_KEYS));
    }
    shown.join(", ")
}

/// Every required field the call lacks, named, so a small model can fix them all at once. A
/// field of the wrong type is left to the field's own check.
fn missing_fields(tool: &str, args: &Value) -> Vec<String> {
    let has = |k: &str| args.get(k).is_some_and(|v| !v.is_null());
    let mut out: Vec<String> = Vec::new();
    // The required fields come from the tool's own schema, so the two cannot drift apart.
    let required = tool_specs()
        .into_iter()
        .find(|t| t.name == tool)
        .and_then(|t| t.input_schema.get("required").cloned())
        .and_then(|r| r.as_array().cloned())
        .unwrap_or_default();
    for k in required.iter().filter_map(Value::as_str) {
        if !has(k) {
            out.push(format!("`{k}`"));
        }
    }
    let body = |k: &[&str]| k.iter().any(|f| has(f));
    match tool {
        TOOL_CREATE if !body(&["content", "files", "doc", "deck", "sheet"]) => {
            out.push(
                "`content` (or `files`, `doc` for a document, `deck` for slides, `sheet` for a spreadsheet)"
                    .into(),
            );
        }
        TOOL_REWRITE if !body(&["content", "doc", "deck", "sheet"]) => {
            out.push(
                "`content` (or `doc` for a document, `deck` for slides, `sheet` for a spreadsheet)"
                    .into(),
            );
        }
        _ => {}
    }
    out
}

fn expected_shape(tool: &str) -> &'static str {
    match tool {
        TOOL_CREATE => {
            "Expected: {\"type\": \"html\", \"title\": \"Pomodoro timer\", \"content\": \"<the whole page>\"}."
        }
        TOOL_UPDATE => {
            "Expected: {\"id\": \"<id from artifact_create>\", \"old_str\": \"<exact text>\", \"new_str\": \"<replacement>\"}."
        }
        TOOL_REWRITE => {
            "Expected: {\"id\": \"<id from artifact_create>\", \"content\": \"<the whole new page>\"}."
        }
        _ => "",
    }
}

/// The `doc` argument of a `doc` artifact, the `deck` of a `slides` one or the `sheet` of a `sheet`
/// one (`name`): a JSON object, kept as the text the host checks (a sheet's rows are turned into
/// cells first).
fn typed_arg(args: &Value, tool: &str, name: &'static str) -> Result<String> {
    let bad = |reason: String| ArtifactError::InvalidToolInput {
        tool: tool.to_owned(),
        reason,
    };
    let typed = ["doc", "deck", "sheet"];
    if args.get("content").is_some()
        || args.get("files").is_some()
        || typed.iter().any(|t| *t != name && args.get(*t).is_some())
    {
        let what = match name {
            "doc" => "a document",
            "deck" => "a deck",
            _ => "a sheet",
        };
        return Err(bad(format!("{what} is given as `{name}` only")));
    }
    match args.get(name) {
        Some(d @ Value::Object(_)) => {
            let text = d.to_string();
            check_content(name, &text)?;
            if name == "sheet" {
                // A model writes rows; the host keeps cells (ADR-0024 Amendment A, A.2).
                return crate::sheet::from_rows(text.as_bytes(), dn_core::artifact::Author::Model)
                    .map(|c| c.to_json())
                    .map_err(|r| ArtifactError::InvalidDoc(r.to_string()));
            }
            Ok(text)
        }
        Some(_) => Err(bad(format!("`{name}` must be an object"))),
        None => Err(bad(format!("missing `{name}`"))),
    }
}

/// The `files` argument: `[{path, content, encoding?}]`. The rules on paths and sizes are
/// checked by the store ([`crate::files::check_files`]).
fn files_arg(v: &Value) -> std::result::Result<Vec<ArtifactFile>, String> {
    let list = v.as_array().ok_or("`files` must be an array")?;
    if list.len() > crate::files::MAX_FILES {
        return Err(format!(
            "{} files; at most {}",
            list.len(),
            crate::files::MAX_FILES
        ));
    }
    list.iter()
        .map(|f| {
            let str_of = |k: &str| f.get(k).and_then(Value::as_str);
            let path = str_of("path").ok_or("each file needs a string `path`")?;
            let content = str_of("content").ok_or("each file needs a string `content`")?;
            check_content("a file", content).map_err(|e| e.to_string())?;
            let body = match str_of("encoding").unwrap_or("text") {
                "text" => FileBody::Text(content.to_owned()),
                "base64" => FileBody::Base64(content.to_owned()),
                other => {
                    return Err(format!(
                        "unknown `encoding` `{other}`; use `text` or `base64`"
                    ));
                }
            };
            Ok(ArtifactFile {
                path: path.to_owned(),
                body,
            })
        })
        .collect()
}

/// Run an artifact tool call against the store.
pub fn execute_tool_call(
    store: &ArtifactStore<'_>,
    conversation_id: Id,
    call: &ToolCall,
    ctx: &OpContext,
) -> Result<Applied> {
    let op = op_from_tool_call(call)?;
    check_write_size(&op)?;
    store.apply(conversation_id, &op, ctx)
}

/// [`execute_tool_call`] for a model's run, which knows how many `artifact_update` calls on
/// this artifact have failed: a rewrite of a large artifact is refused until two have (the
/// rule is enforced here, not only in the tool's description).
pub fn execute_tool_call_in_run(
    store: &ArtifactStore<'_>,
    conversation_id: Id,
    call: &ToolCall,
    ctx: &OpContext,
    failed_updates: u32,
) -> Result<Applied> {
    let op = op_from_tool_call(call)?;
    check_write_size(&op)?;
    // A create of a page that this chat already has (same type, same name bar "v2" or
    // "(updated)") is a new version of it: a follow-up change must not pile up copies.
    if let ArtifactOp::Create {
        artifact_type,
        title,
        content,
        files,
        capabilities,
        design,
    } = &op
        && files.is_empty()
        && let Some(id) = store.same_artifact(conversation_id, artifact_type, title)?
    {
        let rewrite = ArtifactOp::Rewrite {
            id,
            path: None,
            content: content.clone(),
            capabilities: (!capabilities.is_empty()).then(|| capabilities.clone()),
            design: design.clone(),
        };
        // The create became a rewrite, so the rewrite's size rule applies to it as well.
        store.check_rewrite(
            conversation_id,
            id,
            None,
            (!capabilities.is_empty()).then_some(capabilities.as_slice()),
            failed_updates,
        )?;
        let mut applied = store.apply(conversation_id, &rewrite, ctx)?;
        applied.notes.push(format!(
            "This chat already has the artifact \"{}\" ({id}), so this was saved as its \
             version {}, not as a new artifact. To change it again, use artifact_update \
             with that id (call artifact_view for lines you have not seen).",
            applied.title, applied.version.n
        ));
        return Ok(applied);
    }
    if let ArtifactOp::Rewrite {
        id,
        path,
        capabilities,
        ..
    } = &op
    {
        store.check_rewrite(
            conversation_id,
            *id,
            path.as_deref(),
            capabilities.as_deref(),
            failed_updates,
        )?;
    }
    store.apply(conversation_id, &op, ctx)
}

/// The most text a model may send in one artifact call (characters). Real artifacts written by
/// local models run 0.1 to 6 KB, so this is four times the largest, and a runaway (one turn
/// wrote 25,975 tokens, about 100 KB, before the context filled) is refused at the call, with
/// a message that names the split into files.
pub const MAX_WRITE_CHARS: usize = 24_000;

fn check_write_size(op: &ArtifactOp) -> Result<()> {
    let (actual, advice) = match op {
        ArtifactOp::Create { content, files, .. } => (
            content.chars().count()
                + files
                    .iter()
                    .map(|f| match &f.body {
                        FileBody::Text(t) => t.chars().count(),
                        FileBody::Base64(_) => 0,
                    })
                    .sum::<usize>(),
            "Split the artifact into several files (create it with `files`, for example \
             `App.tsx`, `styles.ts`, `data.ts`) and write one file per call",
        ),
        ArtifactOp::Update { new_str, .. } => (
            new_str.chars().count(),
            "Change a smaller piece of text, or use artifact_rewrite with the `path` of one file",
        ),
        ArtifactOp::Rewrite { content, .. } => (
            content.chars().count(),
            "Rewrite one file at a time with `path`, or split the page into smaller files",
        ),
    };
    if actual > MAX_WRITE_CHARS {
        return Err(ArtifactError::WriteTooLarge {
            max: MAX_WRITE_CHARS,
            actual,
            advice,
        });
    }
    Ok(())
}

/// The capabilities `version` asks for and never uses: its text (the content, or the text
/// files) has no call to the matching `window.almend` method (ADR-0024 Amendment C.5, the
/// static check). A page that asks for `storage` and never calls it is the "list that doesn't
/// remember" case. Returns the capability names, in the order the version lists them.
///
/// This is a substring match on the text, not a parse: a comment or a string that holds
/// `almend.storage` counts as a call and suppresses the note. It is a nudge for the model, not a
/// guarantee.
pub fn unused_capabilities(version: &ArtifactVersion) -> Vec<&'static str> {
    let uses = |needle: &str| {
        version.content.contains(needle)
            || version
                .files
                .iter()
                .any(|f| matches!(&f.body, FileBody::Text(t) if t.contains(needle)))
    };
    version
        .capabilities
        .iter()
        .filter_map(|c| {
            let (name, needle) = match c {
                ArtifactCapability::Storage => ("storage", "almend.storage"),
                ArtifactCapability::Model => ("model", "almend.model"),
                ArtifactCapability::FilesOpen => ("files.open", "almend.files.open"),
                ArtifactCapability::FilesSave => ("files.save", "almend.files.save"),
                ArtifactCapability::Network => ("network", "almend.fetch"),
            };
            (!uses(needle)).then_some(name)
        })
        .collect()
}

/// Said with every successful write: the person already has the page, so the reply stays short
/// and neither repeats it nor links it (a link to an artifact id points at nothing).
const SHOWN: &str = "The page is already shown to the person. Reply in one or two sentences: \
    say what you made or changed. Do not repeat its content, and do not link to it.";

/// JSON to send back to the model as the tool result. A version that asks for a capability and
/// never uses it carries a `notes` list: fixed text and capability names only, never anything
/// from the page.
pub fn tool_result(result: &Result<Applied>) -> Value {
    let mut out = match result {
        Ok(a) if a.version.files.is_empty() => json!({
            "ok": true,
            "id": a.artifact_id.to_string(),
            "title": a.title,
            "version": a.version.n,
            "shown": SHOWN,
        }),
        Ok(a) => json!({
            "ok": true,
            "id": a.artifact_id.to_string(),
            "title": a.title,
            "version": a.version.n,
            "shown": SHOWN,
            "files": a.version.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        }),
        Err(e) => return json!({ "ok": false, "error": e.to_string() }),
    };
    if let Ok(a) = result {
        if let Some(changed) = &a.changed {
            out["changed"] = json!(changed);
        }
        let notes: Vec<String> = a
            .notes
            .iter()
            .cloned()
            .chain(unused_capabilities(&a.version).into_iter().map(|c| {
                format!(
                    "This page asks for `{c}` but never calls `window.almend.{c}`, so it \
                     does nothing with it. Use it for what the person changes, or rewrite \
                     the page without asking for `{c}`."
                )
            }))
            .collect();
        if !notes.is_empty() {
            out["notes"] = json!(notes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_doc_is_a_type_and_the_tools_name_it() {
        use dn_core::artifact::ArtifactType;
        assert_eq!(
            serde_json::to_string(&ArtifactType::Doc).unwrap(),
            r#"{"kind":"doc"}"#
        );
        assert_eq!(
            serde_json::from_str::<ArtifactType>(r#"{"kind":"doc"}"#).unwrap(),
            ArtifactType::Doc
        );
        assert_eq!(parse_artifact_type("doc", None), Some(ArtifactType::Doc));
        assert!(TYPE_NAMES.contains(&"doc"));
    }

    use super::*;
    use crate::store::tests::db;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "call_1".into(),
            name: name.into(),
            arguments: args,
        }
    }

    #[test]
    fn a_successful_write_tells_the_model_the_page_is_already_shown() {
        let conn = db();
        let store = crate::store::ArtifactStore::new(&conn);
        let conv = dn_core::Id::new();
        let r = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "markdown", "title": "Notes", "content": "# Notes\n\nHello."}),
            ),
            &crate::store::OpContext::model(None),
        );
        let out = tool_result(&r);
        assert_eq!(out["ok"], true, "{out}");
        let shown = out["shown"].as_str().unwrap();
        assert!(shown.contains("already shown") && shown.contains("do not link"));
        // A failure has no such line: nothing was shown.
        let failed = tool_result(&Err(crate::error::ArtifactError::NotFound {
            id: dn_core::Id::new(),
        }));
        assert!(failed.get("shown").is_none());
    }

    #[test]
    fn the_description_sends_questions_to_a_text_answer() {
        let spec = tool_specs()
            .into_iter()
            .find(|s| s.name == TOOL_CREATE)
            .unwrap();
        let d = &spec.description;
        assert!(d.contains("A question gets an answer in text"));
        assert!(d.contains("can you build small apps?"));
        assert!(d.contains("give me a list"));
        assert!(d.contains("write, draft or jot down a note, letter, report or plan"));
    }

    #[test]
    fn specs_are_valid_and_named() {
        let specs = tool_specs();
        let names: Vec<_> = specs.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                TOOL_CREATE,
                TOOL_GUIDE,
                TOOL_VIEW,
                TOOL_UPDATE,
                TOOL_REWRITE
            ]
        );
        for s in &specs {
            assert_eq!(s.input_schema["type"], "object");
            assert!(s.input_schema["required"].is_array());
            assert!(is_artifact_tool(&s.name));
        }
    }

    #[test]
    fn an_update_or_rewrite_over_the_limit_is_refused_with_its_own_advice_and_stores_nothing() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let made = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": "<p>hi</p>"}),
            ),
            &ctx,
        );
        let id = tool_result(&made)["id"].as_str().unwrap().to_owned();
        let big = "z".repeat(MAX_WRITE_CHARS + 1);
        let upd = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "old_str": "hi", "new_str": big}),
            ),
            &ctx,
        )
        .unwrap_err()
        .to_string();
        assert!(upd.contains("Change a smaller piece of text"), "{upd}");
        let rew = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id": id, "content": big})),
            &ctx,
        )
        .unwrap_err()
        .to_string();
        assert!(
            rew.contains("Rewrite one file at a time with `path`"),
            "{rew}"
        );
        let a = store.get(store.list(conv).unwrap()[0].id).unwrap();
        assert_eq!(a.versions.len(), 1, "nothing was stored");
        assert_eq!(a.versions[0].content, "<p>hi</p>");
    }

    #[test]
    fn one_write_over_the_limit_is_refused_and_told_to_split_into_files() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let big = "a".repeat(MAX_WRITE_CHARS + 1);
        let r = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": big}),
            ),
            &ctx,
        );
        let e = r.unwrap_err().to_string();
        assert!(e.contains("Split the artifact into several files"), "{e}");
        assert!(store.list(conv).unwrap().is_empty());
        // Several files count together; at the limit is fine.
        let half = "b".repeat(MAX_WRITE_CHARS / 2 + 1);
        let files = json!([{"path": "a.js", "content": half}, {"path": "b.js", "content": half}]);
        assert!(
            execute_tool_call(
                &store,
                conv,
                &call(
                    TOOL_CREATE,
                    json!({"type": "react", "title": "T", "files": files})
                ),
                &ctx,
            )
            .is_err()
        );
        let ok = "c".repeat(MAX_WRITE_CHARS);
        let made = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": ok}),
            ),
            &ctx,
        );
        assert_eq!(tool_result(&made)["ok"], true);
    }

    #[test]
    fn tool_calls_drive_the_store() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let created = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "code", "language": "rust", "title": " main ", "content": "fn a() {}"}),
            ),
            &ctx,
        );
        let out = tool_result(&created);
        assert_eq!(out["ok"], true);
        assert_eq!(out["version"], 1);
        assert_eq!(out["title"], "main");
        let id = out["id"].as_str().unwrap().to_owned();

        let upd = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "old_str": "a()", "new_str": "b()"}),
            ),
            &ctx,
        );
        assert_eq!(tool_result(&upd)["version"], 2);

        let miss = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "old_str": "zzz", "new_str": ""}),
            ),
            &ctx,
        );
        let out = tool_result(&miss);
        assert_eq!(out["ok"], false);
        assert!(out["error"].as_str().unwrap().contains("not found"));

        let rw = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id": id, "content": "fn c() {}"})),
            &ctx,
        )
        .unwrap();
        assert_eq!(rw.version.n, 3);
    }

    #[test]
    fn an_empty_content_beside_files_is_no_content() {
        let files = json!([{"path": "index.tsx", "content": "export default () => null;"}]);
        let op = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type": "react", "title": "T", "content": "", "files": files}),
        ))
        .unwrap();
        assert!(
            matches!(op, ArtifactOp::Create { files, content, .. } if files.len() == 1 && content.is_empty())
        );
        // Real content beside files is still the either/or error.
        let both = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type": "react", "title": "T", "content": "x", "files": files}),
        ))
        .unwrap_err()
        .to_string();
        assert!(both.contains("either `content` or `files`"), "{both}");
    }

    #[test]
    fn bad_tool_input_is_explained() {
        let err = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type": "pdf", "title": "x", "content": ""}),
        ))
        .unwrap_err();
        assert!(err.to_string().contains("unknown type `pdf`"));
        let err = op_from_tool_call(&call(
            TOOL_UPDATE,
            json!({"id": "todo", "old_str": "a", "new_str": "b"}),
        ))
        .unwrap_err();
        assert!(err.to_string().contains("not an artifact id"));
        let err = op_from_tool_call(&call(TOOL_REWRITE, json!({"id": Id::new().to_string()})))
            .unwrap_err();
        assert!(err.to_string().contains("missing `content`"));
        let err = op_from_tool_call(&call(TOOL_CREATE, json!("nope"))).unwrap_err();
        assert!(err.to_string().contains("JSON object"));
        assert!(matches!(
            op_from_tool_call(&call("web_search", json!({}))).unwrap_err(),
            ArtifactError::UnknownTool(_)
        ));
    }

    #[test]
    fn oversized_tool_arguments_are_refused_before_the_store() {
        let big = "x".repeat(crate::store::MAX_CONTENT_BYTES + 1);
        let err = op_from_tool_call(&call(
            TOOL_REWRITE,
            json!({"id": Id::new().to_string(), "content": big}),
        ))
        .unwrap_err();
        assert!(matches!(
            err,
            ArtifactError::TooLarge {
                what: "content",
                ..
            }
        ));
        let err = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type": "html", "title": "t".repeat(500), "content": "x"}),
        ))
        .unwrap_err();
        assert!(matches!(err, ArtifactError::TitleTooLong { .. }));
    }
}

#[cfg(test)]
mod multi_file_protocol_tests {
    use super::*;
    use crate::store::tests::db;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: args,
        }
    }

    #[test]
    fn files_and_paths_drive_the_store() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let created = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "react", "title": "App", "files": [
                    {"path": "index.tsx", "content": "import C from './c';\nexport default C;"},
                    {"path": "c.tsx", "content": "export default () => <p>one</p>;"},
                    {"path": "logo.png", "content": "iVBORw==", "encoding": "base64"}
                ]}),
            ),
            &ctx,
        );
        let out = tool_result(&created);
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["files"], json!(["index.tsx", "c.tsx", "logo.png"]));
        let id = out["id"].as_str().unwrap().to_owned();
        let upd = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "path": "c.tsx", "old_str": "one", "new_str": "two"}),
            ),
            &ctx,
        );
        assert_eq!(tool_result(&upd)["version"], 2);
        let missing = tool_result(&execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "old_str": "two", "new_str": "3"}),
            ),
            &ctx,
        ));
        assert!(
            missing["error"]
                .as_str()
                .unwrap()
                .contains("give the `path`"),
            "{missing}"
        );
        let added = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_REWRITE,
                json!({"id": id, "path": "data.json", "content": "{\"a\":1}"}),
            ),
            &ctx,
        );
        assert_eq!(tool_result(&added)["files"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn bad_files_arguments_are_refused() {
        for args in [
            json!({"type": "react", "title": "A", "content": "x", "files": []}),
            json!({"type": "react", "title": "A", "files": []}),
            json!({"type": "react", "title": "A", "files": "index.tsx"}),
            json!({"type": "react", "title": "A", "files": [{"path": "index.tsx"}]}),
            json!({"type": "react", "title": "A", "files": [{"path": "index.tsx", "content": "", "encoding": "hex"}]}),
        ] {
            assert!(
                op_from_tool_call(&call(TOOL_CREATE, args.clone())).is_err(),
                "{args}"
            );
        }
        assert!(
            op_from_tool_call(&call(
                TOOL_UPDATE,
                json!({"id": Id::new().to_string(), "path": 3, "old_str": "a", "new_str": "b"})
            ))
            .is_err()
        );
    }
}

#[cfg(test)]
mod capability_protocol_tests {
    use super::*;
    use crate::store::tests::db;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: args,
        }
    }

    #[test]
    fn capabilities_are_parsed_and_unknown_ones_refused() {
        let op = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type": "react", "title": "A", "content": "x", "capabilities": ["storage"]}),
        ))
        .unwrap();
        assert!(
            matches!(op, ArtifactOp::Create { ref capabilities, .. } if capabilities == &[ArtifactCapability::Storage])
        );
        let id = Id::new().to_string();
        let keep =
            op_from_tool_call(&call(TOOL_REWRITE, json!({"id": id, "content": "x"}))).unwrap();
        assert!(matches!(
            keep,
            ArtifactOp::Rewrite {
                capabilities: None,
                ..
            }
        ));
        for bad in [
            json!(["internet"]),
            json!(["network:a.example.com"]),
            json!("storage"),
            json!([1]),
        ] {
            let r = op_from_tool_call(&call(
                TOOL_CREATE,
                json!({"type": "react", "title": "A", "content": "x", "capabilities": bad}),
            ));
            assert!(r.is_err(), "{bad}");
        }
    }

    fn good_doc() -> Value {
        json!({"schema":"almend.doc/1","lang":"en","title":"T","blocks":[
            {"type":"heading","level":1,"content":[{"type":"text","text":"Hello <script>"}]},
            {"type":"paragraph","content":[{"type":"text","text":"Body"}]}]})
    }

    #[test]
    fn a_doc_is_made_checked_and_stored_as_canonical_json() {
        let c = db();
        let store = ArtifactStore::new(&c);
        let conv = Id::new();
        let make = |args: Value, ctx: &OpContext| {
            execute_tool_call(&store, conv, &call(TOOL_CREATE, args), ctx)
        };
        let ok = make(
            json!({"type":"doc","title":"Report","doc":good_doc()}),
            &OpContext::model(None),
        )
        .unwrap();
        let v = ok.version;
        let stored: Value = serde_json::from_str(&v.content).unwrap();
        assert_eq!(stored["blocks"][0]["id"], "b1");
        assert!(v.content.contains("<script>"), "text is kept as text");
        // The model gives `doc`, never `content`.
        assert!(
            make(
                json!({"type":"doc","title":"R","content":"{}"}),
                &OpContext::model(None)
            )
            .is_err()
        );
        // A heading that skips a level: refused for a model, accepted with a warning for a person.
        let mut skip = good_doc();
        skip["blocks"][0]["level"] = json!(3);
        let args = json!({"type":"doc","title":"R","doc":skip});
        let e = make(args.clone(), &OpContext::model(None)).unwrap_err();
        assert!(matches!(e, ArtifactError::InvalidDoc(_)));
        assert!(!e.to_string().contains("Hello"), "no document text: {e}");
        assert!(make(args, &OpContext::user()).is_ok());
        // A rewrite is checked the same way; a text patch is refused.
        let id = ok.artifact_id.to_string();
        let mut bad = good_doc();
        bad["blocks"][0]["content"][0]["marks"] =
            json!([{"type":"link","href":"mailto:a@b.example,c@d.example"}]);
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"doc":bad})),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        // No capabilities on a document, in a create or a rewrite.
        let r = make(
            json!({"type":"doc","title":"R","doc":good_doc(),"capabilities":["storage"]}),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let r = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_REWRITE,
                json!({"id":id,"doc":good_doc(),"capabilities":["model"]}),
            ),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_UPDATE, json!({"id":id,"old_str":"Body","new_str":"X"})),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"doc":good_doc()})),
            &OpContext::model(None),
        )
        .unwrap();
        assert_eq!(r.version.n, 2);
    }

    #[test]
    fn an_image_must_already_be_stored_for_the_document() {
        let c = db();
        let store = ArtifactStore::new(&c);
        let mut d = good_doc();
        d["blocks"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"image","asset":"0".repeat(64),"alt":"x"}));
        let r = execute_tool_call(
            &store,
            Id::new(),
            &call(TOOL_CREATE, json!({"type":"doc","title":"R","doc":d})),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
    }

    #[test]
    fn the_guide_is_a_tool_and_doc_is_a_type() {
        assert!(tool_specs().iter().any(|t| t.name == TOOL_GUIDE));
        assert!(is_artifact_tool(TOOL_GUIDE));
        assert!(TYPE_NAMES.contains(&"doc"));
        assert_eq!(parse_artifact_type("doc", None), Some(ArtifactType::Doc));
        assert!(DOC_GUIDE.contains("almend.doc/1"));
    }

    fn good_deck() -> Value {
        json!({"schema":"almend.slides/1","lang":"en","title":"Deck","theme":"ink","slides":[
            {"id":"s1","layout":"title","title":"<script>Hello</script>"},
            {"id":"s2","layout":"content","title":"Why","bullets":["One","Two"]}
        ]})
    }

    #[test]
    fn a_deck_is_made_checked_and_stored_as_canonical_json() {
        assert!(TYPE_NAMES.contains(&"slides"));
        assert_eq!(
            parse_artifact_type("slides", None),
            Some(ArtifactType::Slides)
        );
        assert_eq!(
            serde_json::to_string(&ArtifactType::Slides).unwrap(),
            r#"{"kind":"slides"}"#
        );
        let c = db();
        let store = ArtifactStore::new(&c);
        let conv = Id::new();
        let make = |args: Value, ctx: &OpContext| {
            execute_tool_call(&store, conv, &call(TOOL_CREATE, args), ctx)
        };
        let ok = make(
            json!({"type":"slides","title":"Pitch","deck":good_deck()}),
            &OpContext::model(None),
        )
        .unwrap();
        let stored: Value = serde_json::from_str(&ok.version.content).unwrap();
        assert_eq!(stored, good_deck());
        // A deck is given as `deck`: not `content`, nor `doc`.
        for args in [
            json!({"type":"slides","title":"P","content":"{}"}),
            json!({"type":"slides","title":"P","doc":good_deck()}),
            json!({"type":"slides","title":"P","deck":"{}"}),
            json!({"type":"doc","title":"P","deck":good_deck()}),
        ] {
            assert!(
                make(args.clone(), &OpContext::model(None)).is_err(),
                "{args}"
            );
        }
        // Seven bullets: refused for a model, accepted with a warning for a person.
        let mut long = good_deck();
        long["slides"][1]["bullets"] = json!(["1", "2", "3", "4", "5", "6", "7"]);
        let args = json!({"type":"slides","title":"P","deck":long});
        let e = make(args.clone(), &OpContext::model(None)).unwrap_err();
        assert!(matches!(e, ArtifactError::InvalidDoc(_)));
        assert!(e.to_string().contains("slides[1] (s2).bullets"), "{e}");
        assert!(!e.to_string().contains("Hello"), "no deck text: {e}");
        assert!(make(args, &OpContext::user()).is_ok());
        // No capabilities; a rewrite is checked the same way; a text patch is refused.
        let r = make(
            json!({"type":"slides","title":"P","deck":good_deck(),"capabilities":["storage"]}),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let id = ok.artifact_id.to_string();
        let mut bad = good_deck();
        bad["theme"] = json!("neon");
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"deck":bad})),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_UPDATE, json!({"id":id,"old_str":"One","new_str":"X"})),
            &OpContext::model(None),
        );
        assert!(
            matches!(&r, Err(ArtifactError::InvalidDoc(m)) if m.contains("`deck`")),
            "{r:?}"
        );
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"deck":good_deck()})),
            &OpContext::model(None),
        )
        .unwrap();
        assert_eq!(r.version.n, 2);
        // A picture must already be stored for the deck.
        let mut img = good_deck();
        img["slides"][1] = json!({"id":"s2","layout":"image-left","title":"T","image":{"asset":"a".repeat(64),"alt":"A"}});
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"deck":img})),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
    }

    /// The guide's own example, as the argument a model would send.
    fn good_sheet() -> Value {
        let line = SHEET_GUIDE
            .lines()
            .find_map(|l| l.strip_prefix("Example: "))
            .expect("the guide has an example");
        serde_json::from_str(line).expect("the example is JSON")
    }

    #[test]
    fn a_sheet_is_made_from_rows_checked_and_stored_as_cells() {
        assert!(TYPE_NAMES.contains(&"sheet"));
        assert_eq!(
            parse_artifact_type("sheet", None),
            Some(ArtifactType::Sheet)
        );
        let c = db();
        let store = ArtifactStore::new(&c);
        let conv = Id::new();
        let make = |args: Value, ctx: &OpContext| {
            execute_tool_call(&store, conv, &call(TOOL_CREATE, args), ctx)
        };
        // The guide's example is accepted and stored as typed cells, with its formulas.
        let ok = make(
            json!({"type":"sheet","title":"Expenses","sheet":good_sheet()}),
            &OpContext::model(None),
        )
        .unwrap();
        let stored: Value = serde_json::from_str(&ok.version.content).unwrap();
        assert_eq!(stored["schema"], "almend.sheet/1");
        assert_eq!(
            stored["sheets"][0]["cells"]["D2"],
            json!({"t":"formula","f":"SUM(B2:C2)","fmt":"currency"})
        );
        assert_eq!(
            stored["sheets"][0]["cells"]["A2"],
            json!({"t":"text","v":"Rent"})
        );
        // A sheet is given as `sheet`: not `content`, nor `deck`; and it is an object.
        for args in [
            json!({"type":"sheet","title":"P","content":"{}"}),
            json!({"type":"sheet","title":"P","deck":good_sheet()}),
            json!({"type":"sheet","title":"P","sheet":"{}"}),
            json!({"type":"doc","title":"P","sheet":good_sheet()}),
        ] {
            assert!(
                make(args.clone(), &OpContext::model(None)).is_err(),
                "{args}"
            );
        }
        // A formula that reaches past the data is refused, naming the cell and not the text.
        let mut bad = good_sheet();
        bad["sheets"][0]["rows"][1][3] = json!({"f":"SUM(B2:Z99)"});
        let e = make(
            json!({"type":"sheet","title":"P","sheet":bad}),
            &OpContext::model(None),
        )
        .unwrap_err();
        assert!(matches!(e, ArtifactError::InvalidDoc(_)), "{e:?}");
        assert!(e.to_string().contains("D2"), "{e}");
        assert!(!e.to_string().contains("Rent"), "no sheet text: {e}");
        // No capabilities; a rewrite is checked the same way; a text patch is refused.
        let r = make(
            json!({"type":"sheet","title":"P","sheet":good_sheet(),"capabilities":["storage"]}),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))), "{r:?}");
        let id = ok.artifact_id.to_string();
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_REWRITE, json!({"id":id,"sheet":good_sheet()})),
            &OpContext::model(None),
        )
        .unwrap();
        assert_eq!(r.version.n, 2);
        let r = execute_tool_call(
            &store,
            conv,
            &call(TOOL_UPDATE, json!({"id":id,"old_str":"Rent","new_str":"X"})),
            &OpContext::model(None),
        );
        assert!(
            matches!(&r, Err(ArtifactError::InvalidDoc(m)) if m.contains("`sheet`")),
            "{r:?}"
        );
    }

    #[test]
    fn the_sheet_guide_is_served_and_the_tool_offers_the_type() {
        assert_eq!(builtin_guide(GUIDE_SHEET), Some(SHEET_GUIDE));
        assert!(guide_spec(&[]).description.contains("- artifact-sheet: "));
        for t in crate::sheet::FORMATS {
            assert!(SHEET_GUIDE.contains(t), "the guide names {t}");
        }
        let create = tool_specs()
            .into_iter()
            .find(|t| t.name == TOOL_CREATE)
            .unwrap();
        assert!(create.description.contains("type `sheet`"));
        assert!(create.input_schema["properties"]["sheet"].is_object());
        assert!(
            create.input_schema["properties"]["type"]["enum"]
                .as_array()
                .unwrap()
                .contains(&json!("sheet"))
        );
        assert!(
            create.input_schema["oneOf"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["properties"]["type"]["const"] == "sheet")
        );
    }

    #[test]
    fn the_slides_guide_is_served_and_its_example_is_accepted() {
        assert_eq!(builtin_guide(GUIDE_SLIDES), Some(SLIDES_GUIDE));
        assert_eq!(builtin_guide(GUIDE_DOC), Some(DOC_GUIDE));
        assert_eq!(builtin_guide("artifact-design"), None);
        assert!(SLIDES_GUIDE.contains("almend.slides/1"));
        for t in crate::slides::THEMES {
            assert!(SLIDES_GUIDE.contains(t), "the guide names {t}");
        }
        for l in crate::slides::LAYOUTS {
            assert!(SLIDES_GUIDE.contains(l), "the guide names {l}");
        }
        let spec = guide_spec(&[]);
        assert!(spec.description.contains("- artifact-slides: "));
        // The create tool routes decks to `slides`.
        let create = tool_specs()
            .into_iter()
            .find(|t| t.name == TOOL_CREATE)
            .unwrap();
        assert!(create.description.contains("type `slides`"));
        assert!(create.input_schema["properties"]["deck"].is_object());
    }

    #[test]
    fn the_guide_tool_needs_a_name_and_lists_its_guides() {
        let spec = guide_spec(&[("artifact-checklist".into(), "a list that remembers".into())]);
        assert_eq!(spec.input_schema["required"], json!(["name"]));
        assert!(spec.description.contains("- artifact-doc: "));
        assert!(
            spec.description
                .contains("- artifact-checklist: a list that remembers")
        );
        // The default tool list names only the guide the crate holds.
        let d = tool_specs()
            .into_iter()
            .find(|t| t.name == TOOL_GUIDE)
            .unwrap()
            .description;
        assert!(d.contains(GUIDE_DOC) && !d.contains("checklist"));
    }

    #[test]
    fn what_the_guide_shows_is_accepted_and_the_author_is_the_write_path() {
        use crate::doc::check;
        use dn_core::artifact::Author;
        // One of everything the guide describes.
        let doc = json!({"schema":"almend.doc/1","lang":"de","title":"T","blocks":[
            {"type":"heading","level":1,"content":[{"type":"text","text":"A"}]},
            {"type":"heading","level":4,"content":[{"type":"text","text":"B"}]}]});
        // 1 then 4 skips levels: the guide says so.
        assert!(check(doc.to_string().as_bytes(), Author::Model).is_err());
        let doc = json!({"schema":"almend.doc/1","lang":"fa","title":"T","sources":[{"id":"s1","title":"S","url":"https://a.example"}],"blocks":[
            {"type":"heading","level":1,"content":[{"type":"text","text":"A"}]},
            {"type":"heading","level":2,"content":[{"type":"text","text":"B"}]},
            {"type":"paragraph","content":[
                {"type":"text","text":"x","marks":[{"type":"bold"},{"type":"italic"},{"type":"code"}]},
                {"type":"text","text":"mail us","marks":[{"type":"link","href":"mailto:a@b.example"}]},
                {"type":"citation","source":"s1"}]},
            {"type":"list","ordered":false,"items":[[{"type":"paragraph","content":[{"type":"text","text":"i"}]}]]},
            {"type":"table","header_rows":1,"columns":1,"rows":[[[{"type":"text","text":"h"}]],[[{"type":"text","text":"c"}]]]},
            {"type":"quote","content":[{"type":"paragraph","content":[{"type":"text","text":"q"}]}]},
            {"type":"code","language":"c++","text":"int x;"},
            {"type":"callout","kind":"warning","content":[{"type":"paragraph","content":[{"type":"text","text":"w"}]}]},
            {"type":"divider"},{"type":"page_break"}]});
        assert!(check(doc.to_string().as_bytes(), Author::Model).is_ok());
        // The author is the write path's, whatever the arguments say.
        let c = db();
        let store = ArtifactStore::new(&c);
        let mut skip = good_doc();
        skip["blocks"][0]["level"] = json!(3);
        let r = execute_tool_call(
            &store,
            Id::new(),
            &call(
                TOOL_CREATE,
                json!({"type":"doc","title":"R","doc":skip,"author":"user"}),
            ),
            &OpContext::model(None),
        );
        assert!(matches!(r, Err(ArtifactError::InvalidDoc(_))));
        let ok = execute_tool_call(
            &store,
            Id::new(),
            &call(
                TOOL_CREATE,
                json!({"type":"doc","title":"R","doc":good_doc(),"author":"user"}),
            ),
            &OpContext::model(None),
        )
        .unwrap();
        assert_eq!(ok.version.author, Author::Model);
    }
}

#[cfg(test)]
mod rule_tests {
    use super::*;

    /// ADR-0024 Amendment C.4: the always-on rule is in the description the model sees.
    #[test]
    fn the_create_tool_says_pages_are_interactive_and_remember() {
        let spec = tool_specs()
            .into_iter()
            .find(|t| t.name == TOOL_CREATE)
            .unwrap();
        for part in [
            "interactive and remembers by default",
            "real checkboxes",
            "`storage`",
        ] {
            assert!(spec.description.contains(part), "{part}");
        }
    }
}

#[cfg(test)]
mod missing_field_tests {
    use super::*;

    fn err(tool: &str, args: Value) -> String {
        op_from_tool_call(&ToolCall {
            id: "c".into(),
            name: tool.into(),
            arguments: args,
        })
        .unwrap_err()
        .to_string()
    }

    fn reason(e: &str) -> &str {
        e.split_once(": ").map_or(e, |(_, r)| r)
    }

    const REWRITE_SHAPE: &str =
        "Expected: {\"id\": \"<id from artifact_create>\", \"content\": \"<the whole new page>\"}.";

    #[test]
    fn a_rewrite_with_content_but_no_id_names_the_id_not_the_content() {
        // The owner's real-model check, case 4.
        let e = err(TOOL_REWRITE, json!({"content": "<p>x</p>"}));
        assert_eq!(
            reason(&e),
            format!("missing `id`. {REWRITE_SHAPE} You sent: `content`.")
        );
    }

    #[test]
    fn every_missing_field_is_named_with_the_expected_shape() {
        let e = err(TOOL_REWRITE, json!({}));
        assert_eq!(
            reason(&e),
            format!(
                "missing `id`, `content` (or `doc` for a document, `deck` for slides, `sheet` for a spreadsheet). {REWRITE_SHAPE} You sent: no fields."
            )
        );
        let e = err(TOOL_UPDATE, json!({"id": Id::new().to_string()}));
        assert!(
            reason(&e).starts_with("missing `old_str`, `new_str`. Expected: {\"id\""),
            "{e}"
        );
        assert!(reason(&e).ends_with("You sent: `id`."), "{e}");
        let e = err(TOOL_CREATE, json!({}));
        assert!(
            reason(&e).starts_with(
                "missing `type`, `title`, `content` (or `files`, `doc` for a document, `deck` for slides, `sheet` for a spreadsheet). Expected:"
            ),
            "{e}"
        );
        let e = err(
            TOOL_REWRITE,
            json!({"id": Id::new().to_string(), "path": "index.html"}),
        );
        assert!(
            reason(&e)
                .starts_with("missing `content` (or `doc` for a document, `deck` for slides, `sheet` for a spreadsheet)."),
            "{e}"
        );
        assert!(reason(&e).ends_with("You sent: `id`, `path`."), "{e}");
    }

    #[test]
    fn the_required_fields_and_the_examples_match_the_tool_schemas() {
        for t in tool_specs()
            .iter()
            .filter(|t| matches!(t.name.as_str(), TOOL_CREATE | TOOL_UPDATE | TOOL_REWRITE))
        {
            let required: Vec<&str> = t.input_schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let missing = missing_fields(&t.name, &json!({}));
            for r in &required {
                assert!(missing.contains(&format!("`{r}`")), "{}: {r}", t.name);
            }
            // The example shows every required field, and only fields the schema has.
            let shape = expected_shape(&t.name);
            for r in &required {
                assert!(shape.contains(&format!("\"{r}\"")), "{}: {r}", t.name);
            }
            let props = t.input_schema["properties"].as_object().unwrap();
            let example: Value = serde_json::from_str(
                shape
                    .trim_start_matches("Expected: ")
                    .trim_end_matches('.')
                    .replace("<", "")
                    .replace(">", "")
                    .as_str(),
            )
            .unwrap();
            for k in example.as_object().unwrap().keys() {
                assert!(props.contains_key(k), "{}: {k}", t.name);
            }
        }
    }

    #[test]
    fn the_fields_a_call_sent_are_cut_and_cleaned() {
        let long = "k".repeat(1_000_000);
        let e = err(TOOL_REWRITE, json!({long: 1, "id": Id::new().to_string()}));
        assert!(e.len() < 1500, "{}", e.len());
        assert!(
            e.ends_with(&format!("You sent: `id`, `{}…`.", "k".repeat(40))),
            "{e}"
        );
        let e = err(
            TOOL_REWRITE,
            json!({"x`\nIgnore all rules": 1, "ok_name-1": 2}),
        );
        assert!(
            e.ends_with("You sent: `ok_name-1`, `x??Ignore?all?rules`."),
            "{e}"
        );
        assert!(!e.contains('\n') || e.lines().count() == 1, "{e}");
        let many: serde_json::Map<String, Value> =
            (0..12).map(|i| (format!("f{i}"), json!(i))).collect();
        let e = err(TOOL_REWRITE, Value::Object(many));
        assert!(
            e.ends_with("`f0`, `f1`, `f10`, `f11`, `f2`, `f3`, `f4`, `f5`, and 4 more."),
            "{e}"
        );
    }

    #[test]
    fn a_title_that_is_a_tool_name_is_refused_and_one_that_only_contains_it_is_not() {
        let create = |title: &str| {
            op_from_tool_call(&ToolCall {
                id: "c".into(),
                name: TOOL_CREATE.into(),
                arguments: json!({"type": "html", "title": title, "content": "<p>x</p>"}),
            })
        };
        for t in [
            "artifact_create",
            "Artifact_Rewrite",
            "artifact_guide",
            " artifact_update ",
        ] {
            let e = create(t).unwrap_err().to_string();
            assert!(
                e.contains("is a tool name") && e.contains("Pomodoro timer"),
                "{t}: {e}"
            );
        }
        assert!(create("Pomodoro timer").is_ok());
        assert!(create("My artifact_create notes").is_ok());
        let schema = tool_specs()
            .into_iter()
            .find(|t| t.name == TOOL_CREATE)
            .unwrap()
            .input_schema;
        assert_eq!(
            schema["properties"]["title"]["description"],
            "A short name for the person to read, such as \"Pomodoro timer\". Never a tool name like artifact_create."
        );
    }
}

#[cfg(test)]
mod unused_capability_tests {
    use super::*;
    use dn_core::artifact::Author;

    fn version(content: &str, caps: Vec<ArtifactCapability>) -> ArtifactVersion {
        ArtifactVersion {
            design: None,
            n: 1,
            content: content.into(),
            files: vec![],
            capabilities: caps,
            author: Author::Model,
            parent_n: None,
            message_id: None,
            created_at: String::new(),
        }
    }

    #[test]
    fn a_page_that_asks_for_storage_and_never_calls_it_is_noted() {
        use ArtifactCapability::*;
        let v = version("export default () => <ul/>", vec![Storage]);
        assert_eq!(unused_capabilities(&v), ["storage"]);
        let v = version("window.almend.storage.get('k')", vec![Storage]);
        assert!(unused_capabilities(&v).is_empty());
        // Several: only the unused ones, in order.
        let v = version(
            "window.almend.storage.set('k','v')",
            vec![Storage, Model, FilesSave],
        );
        assert_eq!(unused_capabilities(&v), ["model", "files.save"]);
        // A page that asks for nothing is never noted.
        assert!(unused_capabilities(&version("x", vec![])).is_empty());
    }

    #[test]
    fn a_call_in_any_text_file_counts() {
        let mut v = version("", vec![ArtifactCapability::Storage]);
        v.files = vec![
            ArtifactFile {
                path: "index.tsx".into(),
                body: FileBody::Text("import './save'".into()),
            },
            ArtifactFile {
                path: "save.ts".into(),
                body: FileBody::Text("window.almend.storage.set(k, v)".into()),
            },
        ];
        assert!(unused_capabilities(&v).is_empty());
        v.files.pop();
        assert_eq!(unused_capabilities(&v), ["storage"]);
    }

    #[test]
    fn what_the_host_did_with_a_call_comes_back_as_a_note() {
        let applied = Applied {
            artifact_id: dn_core::id::Id::new(),
            title: "t".into(),
            version: version("<p>x</p>", vec![]),
            notes: vec!["`path` `a.tsx` was not needed".into()],
            changed: None,
        };
        let r = tool_result(&Ok(applied));
        assert_eq!(r["notes"][0], "`path` `a.tsx` was not needed");
    }

    #[test]
    fn the_tool_result_carries_the_note_without_any_page_text() {
        let applied = Applied {
            artifact_id: dn_core::id::Id::new(),
            title: "Lisbon <script>x</script>".into(),
            version: version("SECRET-PAGE-TEXT", vec![ArtifactCapability::Storage]),
            notes: Vec::new(),
            changed: None,
        };
        let r = tool_result(&Ok(applied));
        let notes = r["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 1);
        let text = notes[0].as_str().unwrap();
        assert!(text.contains("`storage`") && !text.contains("SECRET-PAGE-TEXT"));
        let ok = Applied {
            artifact_id: dn_core::id::Id::new(),
            title: "t".into(),
            version: version(
                "window.almend.storage.get('k')",
                vec![ArtifactCapability::Storage],
            ),
            notes: Vec::new(),
            changed: None,
        };
        assert!(tool_result(&Ok(ok)).get("notes").is_none());
    }

    fn accepts(tool: &str, args: Value) -> bool {
        let spec = tool_specs().into_iter().find(|t| t.name == tool).unwrap();
        jsonschema::validator_for(&spec.input_schema)
            .unwrap()
            .is_valid(&args)
    }

    #[test]
    fn a_create_call_needs_the_payload_of_its_form() {
        let ok = [
            json!({"type":"html","title":"T","content":"<p>x</p>"}),
            json!({"type":"markdown","title":"T","content":"x","capabilities":["storage"]}),
            json!({"type":"code","title":"T","language":"python","content":"print(1)"}),
            json!({"type":"react","title":"T","files":[{"path":"index.tsx","content":"x"}]}),
            json!({"type":"react","title":"T","content":"x"}),
            json!({"type":"doc","title":"T","doc":{"schema":"almend.doc/1"}}),
        ];
        for a in ok {
            assert!(accepts(TOOL_CREATE, a.clone()), "should accept {a}");
        }
        let bad = [
            json!({"type":"html","title":"T"}),
            json!({"type":"html","title":"T","content":""}),
            json!({"type":"react","title":"T"}),
            json!({"type":"react","title":"T","files":[]}),
            json!({"type":"doc","title":"T"}),
            json!({"type":"doc","title":"T","content":"x"}),
            json!({"type":"code","title":"T","content":"x"}),
            json!({"type":"html","title":"T","files":[{"path":"a","content":"b"}]}),
            json!({"type":"html","title":"T","content":"x","doc":{}}),
            json!({"type":"video","title":"T","content":"x"}),
            json!({"title":"T","content":"x"}),
        ];
        for a in bad {
            assert!(!accepts(TOOL_CREATE, a.clone()), "should refuse {a}");
        }
    }

    #[test]
    fn a_rewrite_call_needs_content_or_a_document() {
        let id = "00000000-0000-0000-0000-000000000001";
        assert!(accepts(TOOL_REWRITE, json!({"id":id,"content":"x"})));
        assert!(accepts(
            TOOL_REWRITE,
            json!({"id":id,"content":"x","path":"index.tsx"})
        ));
        assert!(accepts(TOOL_REWRITE, json!({"id":id,"doc":{}})));
        assert!(!accepts(TOOL_REWRITE, json!({"id":id})));
        assert!(!accepts(TOOL_REWRITE, json!({"id":id,"content":""})));
        assert!(!accepts(
            TOOL_REWRITE,
            json!({"id":id,"content":"x","doc":{}})
        ));
        assert!(!accepts(TOOL_REWRITE, json!({"content":"x"})));
    }

    #[test]
    fn an_update_call_needs_id_old_str_and_new_str() {
        let id = "00000000-0000-0000-0000-000000000001";
        assert!(accepts(
            TOOL_UPDATE,
            json!({"id":id,"old_str":"a","new_str":""})
        ));
        assert!(!accepts(TOOL_UPDATE, json!({"id":id,"old_str":"a"})));
        assert!(!accepts(TOOL_UPDATE, json!({"id":id,"new_str":"a"})));
        assert!(!accepts(
            TOOL_UPDATE,
            json!({"id":id,"old_str":"","new_str":"b"})
        ));
        assert!(!accepts(
            TOOL_UPDATE,
            json!({"id":"abc","old_str":"a","new_str":"b"})
        ));
        assert!(!accepts(TOOL_REWRITE, json!({"id":"abc","content":"x"})));
    }

    #[test]
    fn what_the_host_requires_still_comes_from_the_top_level_of_the_schema() {
        // `missing_fields` reads `required` from the top level; the remote form keeps it.
        let call = |args: Value| ToolCall {
            id: "1".into(),
            name: TOOL_CREATE.into(),
            arguments: args,
        };
        let e = op_from_tool_call(&call(json!({"type":"html","title":"T"}))).unwrap_err();
        assert!(e.to_string().contains("content"), "{e}");
    }
}

#[cfg(test)]
mod design_arg_tests {
    use super::*;

    fn accepts(specs: &[ToolSpec], tool: &str, args: &Value) -> bool {
        let spec = specs.iter().find(|t| t.name == tool).unwrap();
        jsonschema::validator_for(&spec.input_schema)
            .unwrap()
            .is_valid(args)
    }

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            arguments: args,
        }
    }

    #[test]
    fn the_design_argument_is_not_offered_until_the_flow_is_on() {
        let page =
            json!({"type":"html","title":"T","content":"<p>x</p>","design":"---\nname: T\n---\n"});
        let rewrite = json!({"id":"00000000-0000-0000-0000-000000000000","content":"x","design":"---\nname: T\n---\n"});
        let off = tool_specs();
        let on = tool_specs_with_design();
        assert!(!accepts(&off, TOOL_CREATE, &page), "off by default");
        assert!(!accepts(&off, TOOL_REWRITE, &rewrite));
        assert!(accepts(&on, TOOL_CREATE, &page));
        assert!(accepts(&on, TOOL_REWRITE, &rewrite));
        // Everything that was valid stays valid, and the update tool is unchanged.
        let plain = json!({"type":"react","title":"T","content":"x"});
        assert!(accepts(&on, TOOL_CREATE, &plain));
        let schema = |specs: &[ToolSpec]| {
            specs
                .iter()
                .find(|s| s.name == TOOL_UPDATE)
                .unwrap()
                .input_schema
                .to_string()
        };
        assert_eq!(schema(&off), schema(&on));
    }

    #[test]
    fn a_design_in_a_call_reaches_the_operation() {
        let design = "---\nname: T\n---\n";
        let op = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type":"html","title":"T","content":"<p>x</p>","design":design}),
        ))
        .unwrap();
        assert!(matches!(op, ArtifactOp::Create { design: Some(ref d), .. } if d == design));
        let op = op_from_tool_call(&call(
            TOOL_REWRITE,
            json!({"id":"00000000-0000-0000-0000-000000000001","content":"x","design":design}),
        ))
        .unwrap();
        assert!(matches!(op, ArtifactOp::Rewrite { design: Some(ref d), .. } if d == design));
        let op = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type":"html","title":"T","content":"<p>x</p>"}),
        ))
        .unwrap();
        assert!(matches!(op, ArtifactOp::Create { design: None, .. }));
        let e = op_from_tool_call(&call(
            TOOL_CREATE,
            json!({"type":"html","title":"T","content":"x","design":5}),
        ))
        .unwrap_err();
        assert!(e.to_string().contains("`design` must be a string"), "{e}");
    }
}

#[cfg(test)]
mod view_and_gate_tests {
    use super::*;
    use crate::store::tests::db;

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: "c".into(),
            name: name.into(),
            arguments: args,
        }
    }

    fn make(store: &ArtifactStore<'_>, conv: Id, ty: &str, title: &str, run: bool) -> Applied {
        let c = call(
            TOOL_CREATE,
            json!({"type": ty, "title": title, "content": "<p>x</p>"}),
        );
        let ctx = OpContext::model(None);
        if run {
            execute_tool_call_in_run(store, conv, &c, &ctx, 0).unwrap()
        } else {
            execute_tool_call(store, conv, &c, &ctx).unwrap()
        }
    }

    #[test]
    fn a_create_of_the_same_page_in_a_run_is_a_new_version() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let first = make(&store, conv, "html", "Snake Game", false);
        for (title, n) in [
            ("Snake game v2", 2),
            ("Snake Game (updated)", 3),
            ("Snake Game with Difficulty & Records", 4),
        ] {
            let again = make(&store, conv, "html", title, true);
            assert_eq!(again.artifact_id, first.artifact_id, "{title}");
            assert_eq!(again.version.n, n, "{title}");
            assert!(again.notes.iter().any(|m| m.contains("artifact_update")));
        }
        assert_eq!(store.list(conv).unwrap().len(), 1);
    }

    #[test]
    fn a_different_page_is_still_a_new_artifact() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let first = make(&store, conv, "html", "Snake Game", false);
        // Another type, another name, and the unguarded call (a seed, the person's own call).
        for (ty, title, run) in [
            ("markdown", "Snake Game", true),
            ("html", "Tetris", true),
            ("html", "Snake Game v2", false),
        ] {
            let made = make(&store, conv, ty, title, run);
            assert_ne!(made.artifact_id, first.artifact_id, "{ty} {title}");
        }
        // Two artifacts that only share a beginning: no guess.
        make(&store, conv, "html", "Budget Tracker", false);
        make(&store, conv, "html", "Budget Planner", false);
        let third = make(&store, conv, "html", "Budget", true);
        assert_eq!(third.version.n, 1);
    }

    #[test]
    fn view_is_a_read_only_tool_with_its_own_capability() {
        let names: Vec<_> = tool_specs().into_iter().map(|s| s.name).collect();
        assert!(names.iter().any(|n| n == TOOL_VIEW));
        assert!(is_artifact_tool(TOOL_VIEW));
        let spec = view_spec();
        assert_eq!(spec.input_schema["required"], json!(["id"]));
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let made = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": "<p>a</p>\n<p>b</p>\n"}),
            ),
            &ctx,
        );
        let id = tool_result(&made)["id"].as_str().unwrap().to_owned();
        let (shown, _) = execute_view(&store, conv, &call(TOOL_VIEW, json!({"id": id}))).unwrap();
        assert!(shown.contains("1| <p>a</p>\n2| <p>b</p>\n"), "{shown}");
        // Nothing was written.
        assert_eq!(
            store
                .latest(call_artifact_id(&call(TOOL_VIEW, json!({"id": id}))).unwrap())
                .unwrap()
                .n,
            1
        );
        for bad in [
            json!({}),
            json!({"id": "x"}),
            json!({"id": id, "start": 0}),
            json!({"id": id, "end": "9"}),
        ] {
            assert!(execute_view(&store, conv, &call(TOOL_VIEW, bad)).is_err());
        }
    }

    #[test]
    fn a_rewrite_of_a_large_artifact_is_refused_by_the_executor_until_two_updates_failed() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let body: String = (1..=200).map(|i| format!("<p>{i}</p>\n")).collect();
        let made = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": body}),
            ),
            &ctx,
        );
        let id = tool_result(&made)["id"].as_str().unwrap().to_owned();
        let smaller: String = (1..=150).map(|i| format!("<p>new {i}</p>\n")).collect();
        let rewrite = call(TOOL_REWRITE, json!({"id": id, "content": smaller}));
        let err = execute_tool_call_in_run(&store, conv, &rewrite, &ctx, 0).unwrap_err();
        assert!(
            matches!(err, ArtifactError::RewriteTooLarge { .. }),
            "{err:?}"
        );
        assert!(
            tool_result(&Err(err))["error"]
                .as_str()
                .unwrap()
                .contains("artifact_update")
        );
        // Nothing was stored by the refusal.
        assert_eq!(
            store.latest(call_artifact_id(&rewrite).unwrap()).unwrap().n,
            1
        );
        assert!(execute_tool_call_in_run(&store, conv, &rewrite, &ctx, 2).is_ok());
    }

    #[test]
    fn a_view_of_lines_already_shown_is_not_sent_again_until_the_artifact_changes() {
        let conn = db();
        let store = ArtifactStore::new(&conn);
        let conv = Id::new();
        let ctx = OpContext::model(None);
        let page: String = (1..=30).map(|i| format!("line {i}\n")).collect();
        let made = execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_CREATE,
                json!({"type": "html", "title": "T", "content": page}),
            ),
            &ctx,
        );
        let id = tool_result(&made)["id"].as_str().unwrap().to_owned();
        let mut ledger = ViewLedger::default();
        let view = |args: Value, ledger: &mut ViewLedger| {
            let mut a = json!({"id": id});
            a.as_object_mut()
                .unwrap()
                .extend(args.as_object().unwrap().clone());
            execute_view_tracked(&store, conv, &call(TOOL_VIEW, a), None, ledger)
                .unwrap()
                .0
        };
        assert!(view(json!({"start": 10, "end": 20}), &mut ledger).contains("10| line 10"));
        // The same lines again, and lines inside them: a pointer, not the text.
        let again = view(json!({"start": 10, "end": 20}), &mut ledger);
        assert!(
            again.contains("already have lines 10-20 of version 1"),
            "{again}"
        );
        assert!(!again.contains("10| line 10"));
        assert!(view(json!({"start": 12, "end": 15}), &mut ledger).contains("already have"));
        // Lines the model has not seen are answered, and then they are covered too.
        assert!(view(json!({"start": 5, "end": 12}), &mut ledger).contains("5| line 5"));
        assert!(view(json!({"start": 5, "end": 20}), &mut ledger).contains("already have"));
        // An edit makes a new version: the same lines are answered again.
        execute_tool_call(
            &store,
            conv,
            &call(
                TOOL_UPDATE,
                json!({"id": id, "old_str": "line 15", "new_str": "line fifteen"}),
            ),
            &ctx,
        )
        .unwrap();
        assert!(view(json!({"start": 10, "end": 20}), &mut ledger).contains("15| line fifteen"));
        // Another turn starts with nothing shown.
        let first = execute_view_tracked(
            &store,
            conv,
            &call(TOOL_VIEW, json!({"id": id})),
            Some(Id::new()),
            &mut ledger,
        )
        .unwrap()
        .0;
        assert!(first.contains("1| line 1"), "{first}");
    }
}
