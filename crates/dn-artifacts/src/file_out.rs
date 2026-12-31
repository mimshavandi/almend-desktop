//! Files in the chat (ADR-0047): the `file_create` tool. The model gives a typed document, never
//! code; the host checks it, and builds the file again from the stored call each time the person
//! presses Download. Nothing here writes to disk. Step 1 makes CSV only: a type is offered in
//! the tool's schema only when its writer exists, so a model is never offered a file the app
//! can't make.

use dn_core::chat::ToolSpec;
use serde_json::{Value, json};

/// The model-facing tool name.
pub const TOOL_NAME: &str = "file_create";
/// Its capability id in the agent manifest.
pub const CAPABILITY_ID: &str = "files.create";

/// The most characters of document in one call (the cap of one artifact write).
///
/// This also bounds the work and the size. ADR-0047's 25 MB per file and 30 seconds to build
/// one cannot be reached by a CSV: 24,000 characters of document make a file of well under
/// 100 KB (a character is at most four bytes, and a quote doubles at most one more), and
/// building it is one pass over that text, so neither limit is enforced here. The types that
/// can reach them (xlsx, pptx, docx, pdf) enforce both when their writers are added.
pub const MAX_DOCUMENT_CHARS: usize = 24_000;
/// The most files one answer makes.
pub const MAX_PER_ANSWER: usize = 5;
/// The most files one chat holds.
pub const MAX_PER_CHAT: usize = 50;
/// The most versions of one name in one chat.
pub const MAX_VERSIONS: usize = 20;
/// The most columns of a table.
pub const MAX_COLUMNS: usize = 50;
/// The most characters of a file name without its extension.
pub const MAX_STEM_CHARS: usize = 80;
/// The most characters of one cell.
const MAX_CELL_CHARS: usize = 2_000;

/// A kind of file the app can write now. Step 1 of ADR-0047 has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Csv,
}

/// The types offered in the tool's schema: those whose writer exists in this build.
pub const OFFERED: [&str; 1] = ["csv"];

impl FileType {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "csv" => Some(Self::Csv),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
        }
    }
}

/// One checked call: what `file_create` asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct FileCall {
    pub file_type: FileType,
    /// The file name without its extension.
    pub stem: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

/// One value of a table.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Text(String),
    /// A number, as JSON wrote it.
    Number(String),
    Bool(bool),
    Empty,
}

/// What a built file is.
#[derive(Debug, PartialEq, Eq)]
pub struct Built {
    pub bytes: Vec<u8>,
    /// Text cells that started with `=`, `+`, `-` or `@` and got a leading quote.
    pub guarded: usize,
}

impl FileCall {
    /// The file's name with its extension.
    pub fn file_name(&self) -> String {
        format!("{}.{}", self.stem, self.file_type.extension())
    }

    /// What two calls share when they are versions of one file: the name and type, compared
    /// without case (a file system may not tell `Budget` from `budget`).
    pub fn key(&self) -> String {
        self.file_name().to_lowercase()
    }
}

/// What a chat already holds of the files that were made (calls that got an answer of
/// success; a refused call is not a file).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    /// All files in the chat.
    pub all: usize,
    /// Those with the same [`FileCall::key`] as the call being checked.
    pub same: usize,
}

/// Whether the host accepts `call`, given what the chat holds and what this answer already
/// made. The host and the eval both run this, so both refuse the same calls. Every refusal is
/// phrased for the model.
pub fn admit(call: &FileCall, held: Held, made_in_answer: usize) -> Result<(), String> {
    // The same name rules as every save; the extension is ours.
    if crate::save_name::save_name(&call.file_name()).is_err() {
        return Err(format!(
            "The file name isn't allowed. Use letters, digits, spaces and - _ . ( ) only, \
             no leading or trailing dot or space, and no more than {MAX_STEM_CHARS} characters."
        ));
    }
    if made_in_answer >= MAX_PER_ANSWER {
        return Err(format!(
            "An answer makes at most {MAX_PER_ANSWER} files. Tell the person which ones are left to ask for."
        ));
    }
    if held.all + made_in_answer >= MAX_PER_CHAT {
        return Err(format!(
            "This chat already holds {MAX_PER_CHAT} files, the most there can be. Say so to the person."
        ));
    }
    if held.same >= MAX_VERSIONS {
        return Err(format!(
            "This file already has {MAX_VERSIONS} versions, the most there can be. Use another name."
        ));
    }
    Ok(())
}

/// Refuses control characters rather than changing them. A tab or a carriage return in a cell
/// could be turned into a space, but the model would then not know its text was changed; a
/// refusal tells it to send plain text. A newline is allowed in a cell (a quoted CSV field
/// holds one); a name and a column name may not have one.
fn no_control(s: &str, what: &str, allow_newline: bool) -> Result<(), String> {
    match s
        .chars()
        .find(|c| c.is_control() && !(allow_newline && *c == '\n'))
    {
        Some(_) => Err(format!("{what} has a control character; plain text only")),
        None => Ok(()),
    }
}

/// Checks the arguments of a `file_create` call. Every problem is phrased for the model.
pub fn parse_call(args: &Value) -> Result<FileCall, String> {
    let Some(obj) = args.as_object() else {
        return Err("Give an object with `type`, `name` and `document`.".into());
    };
    let t = obj.get("type").and_then(Value::as_str).unwrap_or("");
    let file_type = FileType::parse(t).ok_or_else(|| {
        format!(
            "`type` must be one of: {}. Other file types can't be made yet: say so to the person, \
             and offer a CSV (a spreadsheet program opens it).",
            OFFERED.join(", ")
        )
    })?;
    let stem = obj.get("name").and_then(Value::as_str).unwrap_or("").trim();
    if stem.is_empty() {
        return Err("Give a `name` for the file, without its extension.".into());
    }
    if stem.chars().count() > MAX_STEM_CHARS {
        return Err(format!("`name` is at most {MAX_STEM_CHARS} characters."));
    }
    no_control(stem, "`name`", false)?;
    let document = obj
        .get("document")
        .filter(|d| d.is_object())
        .ok_or("Give the `document`: {\"columns\": [...], \"rows\": [[...], ...]}.")?;
    let size = serde_json::to_string(document)
        .map(|s| s.chars().count())
        .unwrap_or(usize::MAX);
    if size > MAX_DOCUMENT_CHARS {
        return Err(format!(
            "The document is {size} characters; one call takes at most {MAX_DOCUMENT_CHARS}. \
             Make fewer rows, or split the data into two files with different names."
        ));
    }
    let columns = document
        .get("columns")
        .and_then(Value::as_array)
        .ok_or("`document.columns` must be a list of column names.")?;
    if columns.is_empty() || columns.len() > MAX_COLUMNS {
        return Err(format!("A table has 1 to {MAX_COLUMNS} columns."));
    }
    let mut names = Vec::with_capacity(columns.len());
    for (i, c) in columns.iter().enumerate() {
        let s = c
            .as_str()
            .ok_or_else(|| format!("Column {} is not text.", i + 1))?;
        if s.chars().count() > MAX_CELL_CHARS {
            return Err(format!("Column {} name is too long.", i + 1));
        }
        no_control(s, &format!("Column {} name", i + 1), false)?;
        names.push(s.to_owned());
    }
    let rows = document
        .get("rows")
        .and_then(Value::as_array)
        .ok_or("`document.rows` must be a list of rows, each a list with one value per column.")?;
    let mut out = Vec::with_capacity(rows.len());
    for (r, row) in rows.iter().enumerate() {
        let cells = row
            .as_array()
            .ok_or_else(|| format!("Row {} is not a list.", r + 1))?;
        if cells.len() != names.len() {
            return Err(format!(
                "Row {} has {} values and there are {} columns; every row has one value per column.",
                r + 1,
                cells.len(),
                names.len()
            ));
        }
        let mut row_out = Vec::with_capacity(cells.len());
        for (c, v) in cells.iter().enumerate() {
            let at = || format!("Row {}, column {}", r + 1, c + 1);
            row_out.push(match v {
                Value::String(s) => {
                    if s.chars().count() > MAX_CELL_CHARS {
                        return Err(format!(
                            "{} is longer than {MAX_CELL_CHARS} characters.",
                            at()
                        ));
                    }
                    no_control(s, &at(), true)?;
                    Cell::Text(s.clone())
                }
                Value::Number(n) => {
                    if n.as_f64().is_none_or(|f| !f.is_finite()) {
                        return Err(format!("{} is not a finite number.", at()));
                    }
                    Cell::Number(n.to_string())
                }
                Value::Bool(b) => Cell::Bool(*b),
                Value::Null => Cell::Empty,
                _ => {
                    return Err(format!(
                        "{} must be text, a number, true or false, or null.",
                        at()
                    ));
                }
            });
        }
        out.push(row_out);
    }
    Ok(FileCall {
        file_type,
        stem: stem.to_owned(),
        columns: names,
        rows: out,
    })
}

/// A text cell a spreadsheet program would run as a formula.
fn runs_as_formula(s: &str) -> bool {
    s.starts_with(['=', '+', '-', '@'])
}

fn field(out: &mut String, text: &str) {
    if text.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}

/// Builds the file. A CSV is UTF-8 with a byte-order mark (so Excel reads accents), lines end
/// in CRLF (RFC 4180). A text cell that starts like a formula gets a leading `'`; numbers are
/// never changed.
pub fn build(call: &FileCall) -> Built {
    let mut guarded = 0;
    let mut out = String::from('\u{feff}');
    let mut text = |out: &mut String, s: &str| {
        if runs_as_formula(s) {
            guarded += 1;
            field(out, &format!("'{s}"));
        } else {
            field(out, s);
        }
    };
    for (i, c) in call.columns.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        text(&mut out, c);
    }
    out.push_str("\r\n");
    for row in &call.rows {
        for (i, cell) in row.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            match cell {
                Cell::Text(s) => text(&mut out, s),
                Cell::Number(n) => out.push_str(n),
                Cell::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
                Cell::Empty => {}
            }
        }
        out.push_str("\r\n");
    }
    Built {
        bytes: out.into_bytes(),
        guarded,
    }
}

/// What the tool answers the model for an accepted call.
pub fn reply(call: &FileCall) -> String {
    let built = build(call);
    let mut s = format!(
        "Made \"{}\": {} rows, {} columns. It shows in the chat as a file card with a Download \
         button, so don't link it or explain how to save it.",
        call.file_name(),
        call.rows.len(),
        call.columns.len()
    );
    if built.guarded > 0 {
        s.push_str(&format!(
            " {} text cell(s) started with = + - or @ and were saved with a leading ' so a \
             spreadsheet program doesn't run them; send numbers as numbers.",
            built.guarded
        ));
    }
    s
}

/// The tool for the model.
pub fn tool_spec() -> ToolSpec {
    ToolSpec {
        name: TOOL_NAME.into(),
        description: DESCRIPTION.into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "type": { "type": "string", "enum": OFFERED, "description": "The kind of file." },
                "name": {
                    "type": "string",
                    "minLength": 1,
                    "maxLength": MAX_STEM_CHARS,
                    "description": "The file name without its extension, such as `December expenses`."
                },
                "document": {
                    "type": "object",
                    "description": "For csv: {\"columns\": [\"Date\", \"Amount\"], \"rows\": [[\"2026-12-01\", 12.5], ...]}. Every row has one value per column: text, a number, true or false, or null.",
                    "properties": {
                        "columns": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": MAX_COLUMNS },
                        "rows": { "type": "array", "items": { "type": "array" } }
                    },
                    "required": ["columns", "rows"]
                }
            },
            "required": ["type", "name", "document"]
        }),
    }
}

const DESCRIPTION: &str = "Make a file for the person to download: a CSV table. Use it when they \
    ask for a file (\"make me a CSV\", \"a spreadsheet file\", \"an Excel file\"), instead of an \
    artifact: the file appears in the chat as a card with a Download button, and nothing else \
    is needed. Never write a page that builds a file. Do not link the file or explain how to \
    save it. Give `type` (csv), `name` (no extension) and `document` with `columns` and `rows`. \
    Excel opens a CSV: when asked for an Excel, Word, slides or PDF file, say plainly that only \
    CSV can be made yet and offer one. A call carries at most 24,000 characters; for more, make \
    a second file with another name. To change a file you made, call again with the same name: \
    it becomes the next version. Send numbers as numbers; text that starts with = + - or @ is \
    saved with a leading '. Returns what was made.";

#[cfg(test)]
mod tests {
    use super::*;

    fn call(doc: Value) -> Value {
        json!({"type": "csv", "name": "December expenses", "document": doc})
    }

    fn ok(doc: Value) -> FileCall {
        parse_call(&call(doc)).unwrap()
    }

    fn text(b: &Built) -> String {
        String::from_utf8(b.bytes.clone()).unwrap()
    }

    #[test]
    fn a_table_becomes_a_csv_with_a_byte_order_mark_and_crlf() {
        let c = ok(json!({"columns": ["Item", "Cost"], "rows": [["Rent", 900], ["Food", 12.5]]}));
        let b = build(&c);
        assert_eq!(text(&b), "\u{feff}Item,Cost\r\nRent,900\r\nFood,12.5\r\n");
        assert_eq!(b.guarded, 0);
        assert_eq!(c.file_name(), "December expenses.csv");
    }

    #[test]
    fn commas_quotes_and_line_breaks_are_quoted() {
        let c = ok(json!({"columns": ["A"], "rows": [["x, y"], ["say \"hi\""], ["two\nlines"]]}));
        assert_eq!(
            text(&build(&c)),
            "\u{feff}A\r\n\"x, y\"\r\n\"say \"\"hi\"\"\"\r\n\"two\nlines\"\r\n"
        );
    }

    #[test]
    fn booleans_and_null_are_written_plainly() {
        let c = ok(json!({"columns": ["A", "B", "C"], "rows": [[true, false, null]]}));
        assert_eq!(text(&build(&c)), "\u{feff}A,B,C\r\nTRUE,FALSE,\r\n");
    }

    #[test]
    fn a_text_cell_that_runs_as_a_formula_gets_a_quote_and_numbers_do_not() {
        let c = ok(json!({
            "columns": ["=SUM(A1)", "ok"],
            "rows": [["=1+1", -5], ["+1", "@x"], ["-3", "x"], ["fine", 0.5]]
        }));
        let b = build(&c);
        assert_eq!(
            text(&b),
            "\u{feff}'=SUM(A1),ok\r\n'=1+1,-5\r\n'+1,'@x\r\n'-3,x\r\nfine,0.5\r\n"
        );
        assert_eq!(b.guarded, 5);
        assert!(reply(&c).contains("5 text cell(s)"));
    }

    #[test]
    fn only_csv_is_offered_and_another_type_is_said_plainly() {
        let e = parse_call(&json!({"type": "xlsx", "name": "a", "document": {}})).unwrap_err();
        assert!(e.contains("csv") && e.contains("can't be made yet"));
        assert_eq!(OFFERED, ["csv"]);
    }

    #[test]
    fn a_bad_call_names_the_problem_for_the_model() {
        let bad = |doc: Value| parse_call(&call(doc)).unwrap_err();
        assert!(bad(json!({"columns": [], "rows": []})).contains("1 to 50 columns"));
        assert!(
            bad(json!({"columns": ["A", "B"], "rows": [["x"]]})).contains("Row 1 has 1 values")
        );
        assert!(bad(json!({"columns": ["A"], "rows": [[{"a": 1}]]})).contains("must be text"));
        assert!(
            bad(json!({"columns": ["A"], "rows": [["a\u{7}b"]]})).contains("control character")
        );
        assert!(bad(json!({"columns": [1], "rows": []})).contains("Column 1 is not text"));
        assert!(parse_call(&json!({"type": "csv", "name": "  ", "document": {}})).is_err());
        assert!(
            parse_call(
                &json!({"type": "csv", "name": "a\nb", "document": {"columns": ["A"], "rows": []}})
            )
            .is_err()
        );
        assert!(parse_call(&json!("csv")).is_err());
    }

    #[test]
    fn a_document_over_the_cap_is_refused_with_the_split_named() {
        let rows: Vec<Value> = (0..2_000)
            .map(|i| json!([format!("row number {i}")]))
            .collect();
        let e = parse_call(&call(json!({"columns": ["A"], "rows": rows}))).unwrap_err();
        assert!(e.contains("24000") && e.contains("two files"));
    }

    #[test]
    fn the_reply_names_the_file_and_never_asks_for_a_link() {
        let c = ok(json!({"columns": ["A"], "rows": [["x"]]}));
        let r = reply(&c);
        assert!(r.contains("December expenses.csv") && r.contains("1 rows, 1 columns"));
        assert!(r.contains("don't link it"));
    }

    #[test]
    fn the_spec_lists_only_the_offered_types_and_asks_for_the_three_fields() {
        let s = tool_spec();
        assert_eq!(s.name, TOOL_NAME);
        assert_eq!(s.input_schema["properties"]["type"]["enum"], json!(["csv"]));
        assert_eq!(
            s.input_schema["required"],
            json!(["type", "name", "document"])
        );
        assert!(
            s.description
                .contains("Never write a page that builds a file")
        );
    }
}
