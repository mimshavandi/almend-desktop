//! "Export chat…": a chat saved as a new folder the person picks a place for.
//!
//! The folder holds `chat.md` (the title, then each message with who wrote it and, for an answer,
//! the model and the web pages it cited) and an `artifacts/` folder with the chat's artifacts, the
//! latest version of each, written the way Artifacts › Export writes them. Only what the chat shows
//! is exported: the version of an answer the person sees, not the earlier ones, and the artifacts'
//! versions that the shown answers made (one made only in an answer that is not shown is left out).
//!
//! Titles, model names and cited addresses are written as plain text (no markup of their own).
//! The text of a message is the chat's own record and is kept as it is, with three exceptions so
//! that opening `chat.md` in a viewer never loads or runs anything and a message can't pass for
//! another turn: an image becomes a link (nothing is fetched), raw HTML is escaped (it shows as
//! text), and a heading of level 1 or 2 is escaped (only Almend's own `##` lines mark a turn).
//! Code blocks and code spans are left alone, except where a viewer might not see them as code
//! (an indented block, a fence inside a list), which are escaped like text. Links in message text
//! are written as they are. An artifact a person edited or rolled back is exported as it stands,
//! even if it was built on an answer that is not shown. A message's origins (ADR-0022 §5) are
//! written under its heading; a redacted message is exported as the marker that replaced it.
//!
//! A chat in incognito mode is not exported: a copy on disk would outlast it.
//!
//! The host shows the folder dialog and writes the files itself, so the page never holds a path.
//! Every name goes through the rules of the artifact export (`save_name`, a new folder that never
//! overwrites, nothing written outside it, no half folder left after a failure).

use crate::artifact_export::{Plan, check_names, plan, write_folder};
use crate::artifact_files::save_name;
use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use dn_artifacts::ArtifactStore;
use dn_core::Id;
use dn_core::artifact::{Artifact, ArtifactType};
use dn_core::chat::{ContentPart, Role};
use dn_core::origin::Origins;
use dn_store::Connection;
use dn_store::chat::{self as store, Conversation, MessageStatus, StoredMessage};
use serde::Serialize;
use std::collections::HashSet;
use std::path::Path;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

/// One artifact as it is written: a file, or a folder of files, under `artifacts/`.
pub struct ArtifactOut {
    pub title: String,
    pub plan: Plan,
}

/// An artifact that was left out, and why (written in `chat.md`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub title: String,
    pub reason: String,
}

impl Skipped {
    fn unreadable(title: &str) -> Self {
        Skipped {
            title: title.to_string(),
            reason: "A file in it couldn't be read.".into(),
        }
    }
}

/// What to write: the folder's name and its files (relative `/` paths).
#[derive(Debug, PartialEq, Eq)]
pub struct Rendered {
    pub folder: String,
    pub files: Vec<(String, Vec<u8>)>,
    /// The artifacts that were left out.
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Serialize)]
pub struct ChatExportResult {
    /// `saved` or `cancelled`.
    pub status: &'static str,
    /// The name of the folder the chat's own folder was made in.
    pub place: Option<String>,
    /// A name was changed to be safe (`.txt` added to a script's).
    pub made_safe: bool,
    /// How many artifacts were left out (listed in `chat.md`).
    pub skipped: usize,
}

/// Characters that can make text read differently from how it is written: controls, characters
/// that change the direction of text, zero-width ones and the "tag" characters that hide text.
fn hidden(c: char) -> bool {
    (c.is_control() && !c.is_whitespace())
        || matches!(
            c,
            '\u{00ad}'
                | '\u{061c}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{feff}'
                | '\u{e0000}'..='\u{e007f}'
        )
}

/// A title on one line, for a heading or a link text.
fn one_line(s: &str) -> String {
    s.chars()
        .filter(|c| !hidden(*c))
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Text from outside (a title, a reason) as plain words: what could start a link, an image, a tag,
/// emphasis, a table cell or a heading is escaped; everything else reads as it is.
fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in one_line(s).chars() {
        if matches!(
            c,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&' | '!' | '~' | '|' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A page the model cited is the web's word: only http and https are links, anything else is
/// shown as plain text, so an exported file never carries a `javascript:` or `file:` link, and
/// a title can't add markup of its own.
fn cited_link(title: &str, url: &str) -> String {
    let url = url.trim();
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && !url
            .chars()
            .any(|c| c.is_whitespace() || hidden(c) || matches!(c, '<' | '>' | '\\'));
    match (ok, one_line(title).is_empty()) {
        (true, true) => format!("[{}](<{url}>)", code(url)),
        (true, false) => format!("[{}](<{url}>)", plain(title)),
        (false, true) => code(url),
        (false, false) => format!("{} ({})", plain(title), code(url)),
    }
}

/// An address as it is written, in a code span (escaped instead when it holds a backtick).
fn code(s: &str) -> String {
    let s = one_line(s);
    if s.contains('`') {
        plain(&s)
    } else {
        format!("`{s}`")
    }
}

/// Code fences as CommonMark reads them: three or more of one character, a closer of the same
/// character, at least as long, up to three spaces in and with nothing after it. Only an opener at
/// the left edge counts: one indented may be inside a list item that the next line ends, so a
/// viewer and this code could disagree about where it closes (`body` escapes those).
#[derive(Default)]
struct Fences {
    /// The character and length of the opener of the fence that is open.
    open: Option<(char, usize)>,
}

impl Fences {
    /// Takes the next line; true when it is a fence line or inside a fenced block.
    fn feed(&mut self, line: &str) -> bool {
        let indent = line.chars().take_while(|c| *c == ' ').count();
        let fence = if indent > 3 {
            None
        } else {
            let rest = &line[indent..];
            rest.chars()
                .next()
                .filter(|c| matches!(c, '`' | '~'))
                .and_then(|c| {
                    let run = rest.chars().take_while(|x| *x == c).count();
                    (run >= 3).then(|| (c, run, &rest[run..]))
                })
        };
        match (self.open, fence) {
            (Some((oc, ol)), Some((c, run, info)))
                if oc == c && run >= ol && info.trim_matches([' ', '\t']).is_empty() =>
            {
                self.open = None;
                true
            }
            (Some(_), _) => true,
            (None, Some(('`', _, info))) if info.contains('`') => false,
            (None, Some((c, run, _))) if indent == 0 => {
                self.open = Some((c, run));
                true
            }
            (None, _) => false,
        }
    }
}

/// Text with its line endings made `\n`: a lone `\r` ends a line in Markdown, `str::lines` doesn't
/// see it.
fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Message text with its code fence closed: a stopped answer often ends inside one, and an open
/// fence would turn everything after it into code.
fn closed_fences(text: &str) -> String {
    let mut out = text.trim_end_matches([' ', '\t', '\n', '\r']).to_string();
    let mut fences = Fences::default();
    for line in out.lines() {
        fences.feed(line);
    }
    if let Some((c, len)) = fences.open {
        out.push('\n');
        out.extend(std::iter::repeat_n(c, len));
    }
    out
}

/// The end of the code span that opens with a run of `run` backticks ending at `from`: the next
/// run of exactly that many.
fn span_end(chars: &[char], from: usize, run: usize) -> Option<usize> {
    let mut j = from;
    while j < chars.len() {
        if chars[j] == '`' {
            let k = chars[j..].iter().take_while(|c| **c == '`').count();
            if k == run {
                return Some(j + k);
            }
            j += k;
        } else {
            j += 1;
        }
    }
    None
}

/// One line of message text with what a viewer would act on made inert: the `!` of `![` is
/// escaped (an image becomes a link; an empty description reads "image"), and a `<` that could
/// start a tag, a comment or an autolink is escaped. Code spans are left alone, but only while
/// every backtick run so far pairs up on its line, so a viewer can't pair them differently
/// (`distrust` turns this off). Returns the line and whether a run was left unmatched (the rest
/// of the paragraph is then distrusted).
fn inert_inline(line: &str, distrust: bool) -> (String, bool) {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut unmatched = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match c {
            '\\' => {
                out.push(c);
                out.extend(next);
                i += if next.is_some() { 2 } else { 1 };
            }
            '`' => {
                let run = chars[i..].iter().take_while(|x| **x == '`').count();
                match (!distrust)
                    .then(|| span_end(&chars, i + run, run))
                    .flatten()
                {
                    Some(end) => {
                        out.extend(&chars[i..end]);
                        i = end;
                    }
                    None => {
                        unmatched |= !distrust;
                        out.extend(&chars[i..i + run]);
                        i += run;
                    }
                }
            }
            '<' if next
                .is_some_and(|n| n.is_ascii_alphabetic() || matches!(n, '/' | '!' | '?')) =>
            {
                out.push_str("\\<");
                i += 1;
            }
            '!' if next == Some('[') => {
                out.push_str("\\!");
                i += 1;
                if chars.get(i + 1) == Some(&']') {
                    out.push_str("[image");
                    i += 1;
                }
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    (out, unmatched)
}

/// Where a viewer may start reading a line's own content: after its indent, and after each quote
/// mark or list marker that can come first (`> `, `- `, `1. `).
fn starts(line: &str) -> Vec<usize> {
    let skip = |from: usize| {
        from + line[from..].len() - line[from..].trim_start_matches([' ', '\t']).len()
    };
    let mut at = skip(0);
    let mut out = vec![at];
    loop {
        let rest = &line[at..];
        let mut it = rest.chars();
        let width = match it.next() {
            Some('>') => 1,
            Some('-' | '+' | '*') if matches!(it.next(), None | Some(' ' | '\t')) => 1,
            Some(d) if d.is_ascii_digit() => {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let mut t = rest[digits..].chars();
                if digits <= 9
                    && matches!(t.next(), Some('.' | ')'))
                    && matches!(t.next(), None | Some(' ' | '\t'))
                {
                    digits + 1
                } else {
                    break;
                }
            }
            _ => break,
        };
        at = skip(at + width);
        out.push(at);
    }
    out
}

/// Whether `rest` (a line's content) is a heading of level 1 or 2, or, after a line of text, the
/// `=` or `-` line that underlines it into one: the lines that could pass for a turn's heading.
fn is_turn_mark(rest: &str, after_text: bool) -> bool {
    let hashes = rest.bytes().take_while(|b| *b == b'#').count();
    if (1..=2).contains(&hashes) && matches!(rest[hashes..].chars().next(), None | Some(' ' | '\t'))
    {
        return true;
    }
    let t = rest.trim_end_matches([' ', '\t']);
    after_text && !t.is_empty() && (t.bytes().all(|b| b == b'=') || t.bytes().all(|b| b == b'-'))
}

/// Message text as it is written to `chat.md` (see the module doc): images become links, raw HTML
/// is escaped, a heading of level 1 or 2 can't pass for the heading of a turn, and an open code
/// fence is closed.
fn body(text: &str) -> String {
    let text = unix_lines(text);
    let mut fences = Fences::default();
    let mut out: Vec<String> = vec![];
    let mut after_text = false;
    let mut distrust = false;
    for line in text.lines() {
        if fences.feed(line) {
            out.push(line.to_string());
            (after_text, distrust) = (false, false);
            continue;
        }
        if line.chars().all(|c| c == ' ' || c == '\t') {
            out.push(String::new());
            (after_text, distrust) = (false, false);
            continue;
        }
        let mut escaped = line.to_string();
        // A fence indented one to three spaces is text here (see `Fences`): its marker is escaped
        // so no viewer opens one that this code doesn't know of.
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if (1..=3).contains(&indent) {
            let rest = &line[indent..];
            if let Some(c) = rest.chars().next().filter(|c| matches!(c, '`' | '~')) {
                if rest.chars().take_while(|x| *x == c).count() >= 3 {
                    escaped.insert(indent, '\\');
                }
            }
        }
        if let Some(p) = starts(line)
            .into_iter()
            .find(|p| is_turn_mark(&line[*p..], after_text))
        {
            escaped.insert(p, '\\');
        }
        // A `|` may make the line a table row, which a viewer splits before it reads code spans.
        let pipe = line.contains('|');
        let (done, unmatched) = inert_inline(&escaped, distrust || pipe);
        distrust |= unmatched || (pipe && line.contains('`'));
        after_text = true;
        out.push(done);
    }
    closed_fences(&out.join("\n"))
}

/// What a message's origins say, written under its heading (ADR-0022 §5: a person's own export
/// may include tagged content, marked with where it came from).
fn origin_note(what: &str, o: &Origins) -> Option<String> {
    (!o.is_empty()).then(|| {
        let ids: Vec<String> = o.iter().map(|(id, _)| code(id.as_str())).collect();
        format!("_{what} content from {}._\n", ids.join(", "))
    })
}

fn who(m: &StoredMessage) -> Option<String> {
    match m.role {
        Role::User => Some("You".to_string()),
        Role::Assistant => Some(match m.model.as_deref() {
            Some(model) if !model.is_empty() => format!("Almend · {}", code(model)),
            _ => "Almend".to_string(),
        }),
        Role::System | Role::Tool => None,
    }
}

/// The markdown of the chat. A turn made of tool calls only, with nothing said, is left out.
pub fn markdown(
    conv: &Conversation,
    messages: &[StoredMessage],
    artifacts: &[(String, String)],
    skipped: &[Skipped],
) -> String {
    let title = plain(&conv.title);
    let mut out = format!("# {}\n", if title.is_empty() { "Chat" } else { &title });
    if let Some(note) = origin_note("The title includes", &conv.title_origins) {
        out.push_str(&format!("\n{note}"));
    }
    for m in messages {
        let Some(who) = who(m) else { continue };
        let text = m.text();
        let images = m
            .content
            .iter()
            .filter(|p| matches!(p, ContentPart::Image { .. }))
            .count();
        if text.trim().is_empty() && images == 0 && m.web_citations.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {who}\n\n"));
        if let Some(note) = origin_note("Includes", &m.origins) {
            out.push_str(&format!("{note}\n"));
        }
        if !text.trim().is_empty() {
            out.push_str(&body(&text));
            out.push('\n');
        }
        if images > 0 {
            out.push_str(&format!(
                "\n_{images} image{} not included in this export._\n",
                if images == 1 { "" } else { "s" }
            ));
        }
        match m.status {
            MessageStatus::Cancelled => out.push_str("\n_This answer was stopped._\n"),
            MessageStatus::Error => out.push_str("\n_This answer failed._\n"),
            MessageStatus::Streaming | MessageStatus::Complete => {}
        }
        if !m.web_citations.is_empty() {
            out.push_str("\nSources:\n\n");
            for c in &m.web_citations {
                out.push_str(&format!(
                    "- {}\n",
                    cited_link(c.title.as_deref().unwrap_or(""), &c.url)
                ));
            }
        }
    }
    if !artifacts.is_empty() {
        out.push_str("\n## Artifacts\n\n");
        for (title, path) in artifacts {
            let title = plain(title);
            out.push_str(&format!(
                "- [{}](<{path}>)\n",
                if title.is_empty() { "Untitled" } else { &title }
            ));
        }
    }
    if !skipped.is_empty() {
        out.push_str("\n## Artifacts not exported\n\n");
        for Skipped { title, reason } in skipped {
            let title = plain(title);
            out.push_str(&format!(
                "- {}: {}\n",
                if title.is_empty() { "Untitled" } else { &title },
                plain(reason)
            ));
        }
    }
    out
}

/// A name not yet taken (compared without case, as a disk that ignores case would): `a.html`,
/// then `a 2.html`, `a 3.html`.
fn free_name(taken: &mut HashSet<String>, name: &str, is_file: bool) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if is_file && !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let mut n = 1u32;
    loop {
        let candidate = if n == 1 {
            name.to_string()
        } else {
            format!("{stem} {n}{ext}")
        };
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// Why the files can't be written together, by the check `write_folder` makes, so the two can't
/// differ; `None` when they can.
fn why_not(files: &[(String, Vec<u8>)]) -> Option<String> {
    check_names(files).err().map(|e| e.message)
}

/// The folder's name and files for a chat. An artifact one of whose file names can't be saved is
/// left out and listed in `chat.md`, so one odd file doesn't lose the chat; `unreadable` are the
/// ones that could not be read at all.
pub fn render(
    conv: &Conversation,
    messages: &[StoredMessage],
    artifacts: Vec<ArtifactOut>,
    unreadable: Vec<Skipped>,
) -> IpcResult<Rendered> {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut listed: Vec<(String, String)> = vec![];
    let mut skipped = unreadable;
    let mut taken = HashSet::new();
    for a in artifacts {
        match a.plan {
            Plan::File { name, bytes } => {
                if let Some(reason) = why_not(&[(name.clone(), vec![])]) {
                    skipped.push(Skipped {
                        title: a.title,
                        reason,
                    });
                    continue;
                }
                let name = free_name(&mut taken, &name, true);
                listed.push((a.title, format!("artifacts/{name}")));
                files.push((format!("artifacts/{name}"), bytes));
            }
            Plan::Folder { name, files: inner } => {
                if let Some(reason) = why_not(&inner) {
                    skipped.push(Skipped {
                        title: a.title,
                        reason,
                    });
                    continue;
                }
                let name = free_name(&mut taken, &name, false);
                listed.push((a.title, format!("artifacts/{name}")));
                for (path, bytes) in inner {
                    files.push((format!("artifacts/{name}/{path}"), bytes));
                }
            }
        }
    }
    files.insert(
        0,
        (
            "chat.md".to_string(),
            markdown(conv, messages, &listed, &skipped).into_bytes(),
        ),
    );
    // The chat's title as a folder name; "Chat" when nothing of it can be one (an empty title,
    // only punctuation, or a name the system reserves).
    let stem = crate::artifact_export::stem(&conv.title, &ArtifactType::Markdown);
    let named = conv.title.chars().any(char::is_alphanumeric);
    let folder = named
        .then(|| save_name(&stem).ok().map(|s| s.name))
        .flatten()
        .or_else(|| save_name("Chat").ok().map(|s| s.name))
        .ok_or_else(|| IpcError::new("internal", "Couldn't name the folder."))?;
    Ok(Rendered {
        folder,
        files,
        skipped,
    })
}

/// The newest version of `a` that a shown answer made, or that no answer made (a person's edit);
/// `None` for an artifact made only in answers that are not shown.
fn shown_version(a: &Artifact, hidden: &HashSet<Id>) -> Option<u32> {
    a.versions
        .iter()
        .rev()
        .find(|v| v.message_id.is_none_or(|m| !hidden.contains(&m)))
        .map(|v| v.n)
}

/// The most characters a path may have: Windows' limit, and a safe size elsewhere. A margin is
/// kept for what the write adds (`.txt`, a ` 2` on a second export).
const PATH_LIMIT: usize = if cfg!(windows) { 259 - 12 } else { 1023 - 12 };

/// Refuses an export whose longest path would pass `limit`, saying so, before anything is written.
fn check_length(parent: &Path, r: &Rendered, limit: usize) -> IpcResult<()> {
    let longest = r
        .files
        .iter()
        .map(|(p, _)| p.chars().count())
        .max()
        .unwrap_or(0);
    let total =
        parent.to_string_lossy().chars().count() + 1 + r.folder.chars().count() + 1 + longest;
    if total > limit {
        return Err(IpcError::new(
            "path_too_long",
            format!(
                "The longest path would be {total} characters and this computer allows {limit}. Pick a place closer to the top of the drive, or give the chat a shorter title."
            ),
        ));
    }
    Ok(())
}

/// Everything to write for a chat, or why it can't be exported.
pub fn prepare(db: &Connection, conversation_id: Id) -> IpcResult<Rendered> {
    let conv = store::get_conversation(db, conversation_id)?;
    if conv.incognito {
        return Err(IpcError::new(
            "invalid_input",
            "An incognito chat can't be exported: a copy on disk would outlast it.",
        ));
    }
    let messages = store::list_messages(db, conversation_id)?;
    if messages
        .iter()
        .any(|m| m.status == MessageStatus::Streaming)
    {
        return Err(IpcError::new(
            "busy",
            "An answer is still being written. Export the chat when it has finished.",
        ));
    }
    if !messages.iter().any(|m| who(m).is_some()) {
        return Err(IpcError::new(
            "empty",
            "This chat has no messages to export yet.",
        ));
    }
    // The answers that are in the chat but not shown (other versions of a turn): what they made
    // is not exported.
    let shown: HashSet<Id> = messages.iter().map(|m| m.id).collect();
    let hidden: HashSet<Id> = store::list_all_messages(db, conversation_id)?
        .into_iter()
        .map(|m| m.id)
        .filter(|id| !shown.contains(id))
        .collect();
    let arts = ArtifactStore::new(db);
    let mut out = vec![];
    let mut unreadable = vec![];
    for summary in arts
        .list(conversation_id)
        .map_err(crate::artifacts::store_error)?
    {
        // One artifact that can't be read is left out and said so, not the whole export lost.
        let Ok(a) = arts.get(summary.id) else {
            unreadable.push(Skipped::unreadable(&summary.title));
            continue;
        };
        let Some(n) = shown_version(&a, &hidden) else {
            continue;
        };
        match plan(&a, Some(n)) {
            Ok(p) => out.push(ArtifactOut {
                title: a.title.clone(),
                plan: p,
            }),
            // A damaged file of one artifact: it is left out and said so.
            Err(_) => unreadable.push(Skipped::unreadable(&a.title)),
        }
    }
    render(&conv, &messages, out, unreadable)
}

/// Saves the chat into a new folder inside a place the person picks.
#[tauri::command]
pub async fn export_chat(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<ChatExportResult> {
    let rendered = crate::commands::blocking(&state, move |s| {
        let db = s.db()?;
        prepare(&db, conversation_id)
    })
    .await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut d = app.dialog().file().set_title("Export chat");
    if let Some(w) = app.get_webview_window("main") {
        d = d.set_parent(&w);
    }
    d.pick_folder(move |p| {
        let _ = tx.send(p);
    });
    let Some(parent) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(ChatExportResult {
            status: "cancelled",
            place: None,
            made_safe: false,
            skipped: 0,
        });
    };
    check_length(&parent, &rendered, PATH_LIMIT)?;
    let place = parent.file_name().map(|n| n.to_string_lossy().into_owned());
    let skipped = rendered.skipped.len();
    let made_safe = tauri::async_runtime::spawn_blocking(move || {
        write_folder(&parent, &rendered.folder, &rendered.files)
    })
    .await
    .map_err(|_| IpcError::new("failed", "Something went wrong. Try again."))??;
    Ok(ChatExportResult {
        status: "saved",
        place,
        made_safe,
        skipped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::chat::WebCitation;

    fn conv(title: &str) -> Conversation {
        Conversation {
            id: Id::new(),
            title: title.into(),
            model: None,
            project_id: None,
            incognito: false,
            created_at: 0,
            updated_at: 0,
            title_origins: Default::default(),
        }
    }

    fn msg(role: Role, text: &str) -> StoredMessage {
        StoredMessage {
            id: Id::new(),
            conversation_id: Id::new(),
            role,
            content: if text.is_empty() {
                vec![]
            } else {
                vec![ContentPart::Text { text: text.into() }]
            },
            tool_calls: vec![],
            tool_call_id: None,
            model: (role == Role::Assistant).then(|| "byok:anthropic:claude-sonnet-5-5".into()),
            status: MessageStatus::Complete,
            finish_reason: None,
            error: None,
            created_at: 0,
            updated_at: 0,
            origins: Default::default(),
            redacted: false,
            web_citations: vec![],
            search_suggestions: None,
            versions: None,
        }
    }

    fn cite(url: &str, title: Option<&str>) -> WebCitation {
        WebCitation {
            url: url.into(),
            title: title.map(str::to_string),
            cited_text: None,
        }
    }

    #[test]
    fn the_markdown_names_who_wrote_each_message_and_keeps_the_text() {
        let md = markdown(
            &conv("Trip\nplans"),
            &[
                msg(Role::User, "Where?"),
                msg(Role::Assistant, "Lisbon.\n\n## Not a heading of ours"),
            ],
            &[],
            &[],
        );
        assert!(md.starts_with("# Trip plans\n"), "{md}");
        assert!(md.contains("\n## You\n\nWhere?\n"));
        assert!(md.contains("\n## Almend · `byok:anthropic:claude-sonnet-5-5`\n\nLisbon."));
        // Only Almend's own `##` lines mark a turn: a heading in a message is escaped.
        assert!(md.contains("\n\\## Not a heading of ours"), "{md}");
        assert_eq!(md.matches("\n## ").count(), 2, "{md}");
    }

    #[test]
    fn a_turn_of_tool_calls_only_and_tool_rows_are_left_out() {
        let md = markdown(
            &conv("T"),
            &[
                msg(Role::User, "hi"),
                msg(Role::Assistant, ""),
                msg(Role::Tool, "tool output"),
                msg(Role::Assistant, "done"),
            ],
            &[],
            &[],
        );
        assert_eq!(md.matches("## Almend").count(), 1, "{md}");
        assert!(!md.contains("tool output"));
    }

    #[test]
    fn stopped_and_failed_answers_say_so() {
        let mut stopped = msg(Role::Assistant, "Half an");
        stopped.status = MessageStatus::Cancelled;
        let mut failed = msg(Role::Assistant, "");
        failed.status = MessageStatus::Error;
        failed.web_citations = vec![cite("https://a.example/x", None)];
        let md = markdown(&conv("T"), &[stopped, failed], &[], &[]);
        assert!(md.contains("_This answer was stopped._"));
        assert!(md.contains("_This answer failed._"));
    }

    #[test]
    fn only_web_links_are_links_and_a_title_cannot_break_out_of_its_link() {
        let mut m = msg(Role::Assistant, "x");
        m.web_citations = vec![
            cite("https://a.example/p?q=1", Some("A [bad]\n title")),
            cite("javascript:alert(1)", Some("Click")),
            cite("file:///etc/passwd", None),
            cite("https://a.example/ x", Some("Space")),
        ];
        let md = markdown(&conv("T"), &[m], &[], &[]);
        assert!(
            md.contains("- [A \\[bad\\] title](<https://a.example/p?q=1>)"),
            "{md}"
        );
        assert!(md.contains("- Click (`javascript:alert(1)`)"), "{md}");
        assert!(md.contains("- `file:///etc/passwd`\n"), "{md}");
        assert!(md.contains("- Space (`https://a.example/ x`)"), "{md}");
        assert!(!md.contains("](<javascript"));
        assert!(!md.contains("](<file"));
    }

    #[test]
    fn a_title_or_address_from_outside_adds_no_markup() {
        // What a Markdown reader would act on: without escaped characters and code spans.
        fn live(line: &str) -> String {
            let mut out = String::new();
            let mut chars = line.chars();
            let mut in_code = false;
            while let Some(c) = chars.next() {
                match c {
                    '\\' => {
                        chars.next();
                    }
                    '`' => in_code = !in_code,
                    c if !in_code => out.push(c),
                    _ => {}
                }
            }
            out
        }
        let mut m = msg(Role::Assistant, "x");
        m.web_citations = vec![
            cite("ftp://x", Some("[click](javascript:alert(1))")),
            cite("javascript:1", Some("<javascript:alert(1)>")),
            cite(
                "https://a.example/<img onerror=x>",
                Some("<img src=x onerror=alert(1)>"),
            ),
            cite("https://a.example/back\\", Some("Slash")),
            cite("https://a.example/ok", Some("A\u{202e}B")),
        ];
        let md = markdown(&conv("# [t](javascript:1) *x*"), &[m], &[], &[]);
        for line in md.lines().filter(|l| l.starts_with("- ")) {
            let l = live(line);
            assert!(!l.contains("](javascript"), "{line}");
            assert!(!l.contains("<img") && !l.contains("<javascript"), "{line}");
        }
        // The chat's title is a plain heading too.
        let heading = live(md.lines().next().unwrap());
        assert!(!heading.contains("](") && !heading.contains('*'), "{md}");
        assert!(
            md.starts_with("# \\# \\[t\\](javascript:1) \\*x\\*\n"),
            "{md}"
        );
        assert!(md.contains("- Slash (`https://a.example/back\\`)"), "{md}");
        assert!(md.contains("- [AB](<https://a.example/ok>)"), "{md}");
        assert!(!md.contains('\u{202e}'));
    }

    #[test]
    fn an_open_code_fence_is_closed_so_what_follows_stays_markdown() {
        let mut stopped = msg(Role::Assistant, "Here:\n```rust\nfn main() {");
        stopped.status = MessageStatus::Cancelled;
        let md = markdown(&conv("T"), &[stopped, msg(Role::User, "next")], &[], &[]);
        assert!(md.contains("fn main() {\n```\n"), "{md}");
        assert!(md.contains("_This answer was stopped._"));
        // The other fence character inside one is only text.
        assert_eq!(closed_fences("~~~\n```\ntext"), "~~~\n```\ntext\n~~~");
        // A closed one is left alone.
        assert_eq!(closed_fences("```\ncode\n```"), "```\ncode\n```");
    }

    #[test]
    fn fences_are_closed_as_markdown_reads_them() {
        // Inside a longer outer fence the inner ``` doesn't close it, so the outer one is closed.
        assert_eq!(
            closed_fences("````md\n```rust\nx"),
            "````md\n```rust\nx\n````"
        );
        // A bare shorter line doesn't close a longer fence either.
        assert_eq!(closed_fences("````\n```"), "````\n```\n````");
        // Balanced nested fences add nothing.
        assert_eq!(
            closed_fences("```md\n```rust\nx\n```"),
            "```md\n```rust\nx\n```"
        );
        // Not fences: a backtick in the info, four spaces of indent, only two characters.
        assert_eq!(
            closed_fences("```x``` text\n    ```\n``"),
            "```x``` text\n    ```\n``"
        );
        assert_eq!(closed_fences("~~~\ncode"), "~~~\ncode\n~~~");
    }

    #[test]
    fn invisible_characters_and_the_model_id_add_nothing() {
        let mut m = msg(Role::Assistant, "x");
        m.model = Some("x [click](javascript:1) <img src=x>".into());
        m.web_citations = vec![cite(
            "https://a.example/",
            Some("\u{200b}\u{feff}\u{e0041}"),
        )];
        let md = markdown(&conv("T"), &[m], &[], &[]);
        assert!(
            md.contains("## Almend · `x [click](javascript:1) <img src=x>`\n"),
            "{md}"
        );
        // A title of only invisible characters is no title: the address stands in.
        assert!(
            md.contains("- [`https://a.example/`](<https://a.example/>)"),
            "{md}"
        );
    }

    #[test]
    fn files_that_would_share_a_name_leave_the_artifact_out() {
        let app = |files: Vec<(&str, &str)>| ArtifactOut {
            title: "App".into(),
            plan: Plan::Folder {
                name: "App".into(),
                files: files
                    .into_iter()
                    .map(|(n, b)| (n.to_string(), b.as_bytes().to_vec()))
                    .collect(),
            },
        };
        for pair in [
            vec![("run.sh", "a"), ("run.sh.txt", "b")],
            vec![("README.md", "a"), ("readme.md", "b")],
            vec![("docs", "a"), ("docs/x.md", "b")],
        ] {
            let r = render(
                &conv("T"),
                &[msg(Role::User, "hi")],
                vec![app(pair)],
                vec![],
            )
            .unwrap();
            assert_eq!(r.skipped.len(), 1);
            assert_eq!(r.skipped[0].title, "App");
            assert!(!r.skipped[0].reason.is_empty());
            // What is left is what `write_folder` accepts.
            let dir = std::env::temp_dir().join(format!("almend-chat-export-{}", Id::new()));
            std::fs::create_dir_all(&dir).unwrap();
            write_folder(&dir, &r.folder, &r.files).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn an_artifact_whose_file_names_cant_be_saved_is_left_out_and_listed() {
        let ok = ArtifactOut {
            title: "Fine".into(),
            plan: Plan::File {
                name: "fine.md".into(),
                bytes: b"x".to_vec(),
            },
        };
        let odd = ArtifactOut {
            title: "App".into(),
            plan: Plan::Folder {
                name: "App".into(),
                files: vec![
                    ("index.html".into(), b"<p>".to_vec()),
                    ("pages/[id].tsx".into(), b"x".to_vec()),
                ],
            },
        };
        let r = render(
            &conv("T"),
            &[msg(Role::User, "hi")],
            vec![ok, odd],
            vec![Skipped::unreadable("Damaged")],
        )
        .unwrap();
        let titles: Vec<&str> = r.skipped.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["Damaged", "App"]);
        let names: Vec<&str> = r.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["chat.md", "artifacts/fine.md"]);
        let md = String::from_utf8(r.files[0].1.clone()).unwrap();
        assert!(md.contains("## Artifacts not exported"));
        // Each says why, in words a person can act on.
        assert!(
            md.contains("- Damaged: A file in it couldn't be read.\n"),
            "{md}"
        );
        assert!(md.contains("- App: "), "{md}");
    }

    #[test]
    fn images_are_counted_not_dropped_silently() {
        let mut m = msg(Role::User, "look");
        m.content.push(ContentPart::Image {
            attachment_id: "a".into(),
            mime_type: "image/png".into(),
        });
        let md = markdown(&conv("T"), &[m], &[], &[]);
        assert!(md.contains("_1 image not included in this export._"));
    }

    #[test]
    fn artifacts_sit_under_artifacts_with_names_that_never_collide() {
        let file = |title: &str, name: &str, body: &str| ArtifactOut {
            title: title.into(),
            plan: Plan::File {
                name: name.into(),
                bytes: body.as_bytes().to_vec(),
            },
        };
        let r = render(
            &conv("My chat"),
            &[msg(Role::User, "hi")],
            vec![
                file("Plan", "Plan.md", "one"),
                file("Plan", "plan.md", "two"),
                ArtifactOut {
                    title: "Site".into(),
                    plan: Plan::Folder {
                        name: "Site".into(),
                        files: vec![("index.html".into(), b"<p>".to_vec())],
                    },
                },
            ],
            vec![],
        )
        .unwrap();
        assert_eq!(r.folder, "My chat");
        let names: Vec<&str> = r.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "chat.md",
                "artifacts/Plan.md",
                "artifacts/plan 2.md",
                "artifacts/Site/index.html"
            ]
        );
        let md = String::from_utf8(r.files[0].1.clone()).unwrap();
        assert!(md.contains("- [Plan](<artifacts/Plan.md>)"));
        assert!(md.contains("- [Plan](<artifacts/plan 2.md>)"));
        assert!(md.contains("- [Site](<artifacts/Site>)"));
    }

    #[test]
    fn a_title_that_isnt_a_safe_name_still_gives_a_folder() {
        for (title, want) in [
            ("", "Chat"),
            ("   ", "Chat"),
            ("a/b:c", "a-b-c"),
            ("???", "Chat"),
            ("con", "Chat"),
            ("NUL", "Chat"),
        ] {
            let r = render(&conv(title), &[msg(Role::User, "x")], vec![], vec![]).unwrap();
            assert_eq!(r.folder, want, "{title:?}");
        }
    }

    #[test]
    fn a_folder_is_written_with_the_chat_and_its_artifacts() {
        let dir = std::env::temp_dir().join(format!("almend-chat-export-{}", Id::new()));
        std::fs::create_dir_all(&dir).unwrap();
        let r = render(
            &conv("Notes"),
            &[msg(Role::User, "hi"), msg(Role::Assistant, "hello")],
            vec![ArtifactOut {
                title: "T".into(),
                plan: Plan::File {
                    name: "t.md".into(),
                    bytes: b"x".to_vec(),
                },
            }],
            vec![],
        )
        .unwrap();
        write_folder(&dir, &r.folder, &r.files).unwrap();
        // A second export never writes into the first.
        write_folder(&dir, &r.folder, &r.files).unwrap();
        assert!(dir.join("Notes/chat.md").is_file());
        assert_eq!(
            std::fs::read(dir.join("Notes/artifacts/t.md")).unwrap(),
            b"x"
        );
        assert!(dir.join("Notes 2/chat.md").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_image_becomes_a_link_and_raw_html_is_only_text() {
        let text = "![pixel](https://t.example/p.gif) and ![](https://t.example/q) and ![ref][r]\n\
                    <img src=x onerror=alert(1)> <script>x</script> <iframe src=y></iframe> <!-- c -->\n\
                    <https://a.example> 1 < 2 and `<b>kept</b>` and `![kept](x)`\n\
                    ```html\n<img src=z>\n![fenced](f)\n```\n\
                    | `a` | `<img>|` |";
        let md = markdown(&conv("T"), &[msg(Role::Assistant, text)], &[], &[]);
        assert!(
            md.contains(
                "\\![pixel](https://t.example/p.gif) and \\![image](https://t.example/q) and \\![ref][r]\n"
            ),
            "{md}"
        );
        assert!(
            !md.replace("![fenced](f)", "")
                .replace("`![kept](x)`", "")
                .replace("\\![", "")
                .contains("!["),
            "{md}"
        );
        assert!(md.contains("\\<img src=x onerror=alert(1)> \\<script>x\\</script> \\<iframe src=y>\\</iframe> \\<!-- c -->\n"), "{md}");
        assert!(md.contains("\\<https://a.example> 1 < 2"), "{md}");
        // Code is left as written, in a span and in a fence.
        assert!(md.contains("`<b>kept</b>`"), "{md}");
        assert!(
            md.contains("```html\n<img src=z>\n![fenced](f)\n```"),
            "{md}"
        );
        // A table row is split before its code spans are read, so nothing in it is trusted.
        assert!(md.contains("| `a` | `\\<img>|` |"), "{md}");
    }

    #[test]
    fn backticks_a_viewer_could_pair_differently_do_not_protect_html() {
        // The first backtick pairs with one on the next line in a viewer, not with its own line's.
        let md = markdown(
            &conv("T"),
            &[msg(Role::Assistant, "`\nx` <img src=a> `")],
            &[],
            &[],
        );
        assert!(md.contains("x` \\<img src=a> `"), "{md}");
        // Backslash-escaped ones aren't spans at all.
        assert_eq!(body("\\`<img>\\`"), "\\`\\<img>\\`");
        // A new paragraph starts afresh.
        assert_eq!(body("`\n\n`<b>` <i>"), "`\n\n`<b>` \\<i>");
    }

    #[test]
    fn a_message_cannot_pass_for_another_turn() {
        let md = markdown(
            &conv("T"),
            &[msg(
                Role::Assistant,
                "ok\n## You\n\nfake\n  # Almend\nAlmend · x\n---\nTitle\n===\n\n---\n### kept\n#hashtag\n```\n## in code\n```",
            )],
            &[],
            &[],
        );
        // The turn's own heading, and the one inside the code block.
        assert_eq!(md.matches("\n## ").count(), 2, "{md}");
        assert!(md.contains("\n\\## You\n"), "{md}");
        assert!(md.contains("\n  \\# Almend\n"), "{md}");
        // A line that would underline the one above it into a heading is text; a rule after a
        // blank line is left alone.
        assert!(
            md.contains("Almend · x\n\\---\nTitle\n\\===\n\n---\n"),
            "{md}"
        );
        // Other headings, a hashtag and code stay as they are.
        assert!(
            md.contains("\n### kept\n#hashtag\n```\n## in code\n```"),
            "{md}"
        );
    }

    #[test]
    fn titles_only_escape_what_matters() {
        assert_eq!(
            plain("Trip to Lisbon (2027): plans, v1.2 - done"),
            "Trip to Lisbon (2027): plans, v1.2 - done"
        );
        assert_eq!(
            plain("a_b *c* [d] <e> #f | g `h` ~i~ !j & k\\"),
            "a\\_b \\*c\\* \\[d\\] \\<e\\> \\#f \\| g \\`h\\` \\~i\\~ \\!j \\& k\\\\"
        );
    }

    #[test]
    fn origins_are_written_under_the_heading_and_a_redacted_message_is_its_marker() {
        use dn_core::origin::{OriginId, Stamp};
        let mut m = msg(Role::Assistant, "From the mail.");
        m.origins = Origins::one(
            OriginId::mcp("gmail").unwrap(),
            Stamp {
                generation: 1,
                first_at_ms: 1,
            },
        );
        let mut gone = msg(Role::Assistant, dn_core::origin::MARKER_REVOKED);
        gone.redacted = true;
        let md = markdown(&conv("T"), &[m, gone], &[], &[]);
        assert!(
            md.contains("\n\n_Includes content from `mcp:gmail`._\n\nFrom the mail.\n"),
            "{md}"
        );
        assert!(md.contains(dn_core::origin::MARKER_REVOKED), "{md}");
        assert_eq!(md.matches("Includes content").count(), 1);
    }

    #[test]
    fn a_path_too_long_is_refused_before_anything_is_written() {
        let r = render(&conv("Notes"), &[msg(Role::User, "hi")], vec![], vec![]).unwrap();
        // `/tmp/x` + `/` + `Notes` + `/` + `chat.md`
        let parent = Path::new("/tmp/x");
        assert!(check_length(parent, &r, 20).is_ok());
        let e = check_length(parent, &r, 19).unwrap_err();
        assert_eq!(e.code, "path_too_long");
        assert!(
            e.message.contains("20 characters") && e.message.contains("19"),
            "{}",
            e.message
        );
    }

    fn state_with_chat(setup: impl FnOnce(&Connection, Id)) -> (crate::state::AppState, Id) {
        let st = crate::state::AppState::in_memory().unwrap();
        let id = {
            let db = st.db().unwrap();
            let id = store::create_conversation(&db, "Chat").unwrap().id;
            setup(&db, id);
            id
        };
        (st, id)
    }

    fn answer(db: &Connection, conv: Id, text: &str) -> Id {
        let m = store::NewMessage {
            role: Role::Assistant,
            model: Some("m".into()),
            ..store::NewMessage::user_text(text)
        };
        store::add_message(db, conv, m).unwrap().id
    }

    fn make(db: &Connection, conv: Id, title: &str, content: &str, by: Option<Id>) -> Id {
        use dn_artifacts::OpContext;
        use dn_core::artifact::ArtifactOp;
        ArtifactStore::new(db)
            .apply(
                conv,
                &ArtifactOp::Create {
                    design: None,
                    capabilities: vec![],
                    files: vec![],
                    artifact_type: ArtifactType::Markdown,
                    title: title.into(),
                    content: content.into(),
                },
                &OpContext::model(by),
            )
            .unwrap()
            .artifact_id
    }

    fn contents(r: &Rendered) -> Vec<(String, String)> {
        r.files
            .iter()
            .map(|(n, b)| (n.clone(), String::from_utf8_lossy(b).into_owned()))
            .collect()
    }

    #[test]
    fn export_refuses_a_chat_still_being_written_an_empty_one_and_an_incognito_one() {
        let (st, streaming) = state_with_chat(|db, c| {
            store::add_message(db, c, store::NewMessage::user_text("hi")).unwrap();
            store::add_message(db, c, store::NewMessage::assistant_placeholder(None)).unwrap();
        });
        let db = st.db().unwrap();
        assert_eq!(prepare(&db, streaming).unwrap_err().code, "busy");
        let empty = store::create_conversation(&db, "Empty").unwrap().id;
        assert_eq!(prepare(&db, empty).unwrap_err().code, "empty");
        // A chat with only tool rows has nothing to say either.
        let tools = store::create_conversation(&db, "Tools").unwrap().id;
        store::add_message(&db, tools, store::NewMessage::tool_result("c", "out")).unwrap();
        assert_eq!(prepare(&db, tools).unwrap_err().code, "empty");
        let secret = store::create_conversation_with(&db, "Secret", None, true)
            .unwrap()
            .id;
        store::add_message(&db, secret, store::NewMessage::user_text("hi")).unwrap();
        assert_eq!(prepare(&db, secret).unwrap_err().code, "invalid_input");
        assert_eq!(prepare(&db, Id::new()).unwrap_err().code, "not_found");
    }

    #[test]
    fn export_writes_the_chat_and_only_the_artifacts_of_the_answers_shown() {
        let (st, conv) = state_with_chat(|db, c| {
            store::turn_versions_on(db).unwrap();
            let q = store::add_message(db, c, store::NewMessage::user_text("make a plan")).unwrap();
            let a = answer(db, c, "Here is the first plan.");
            let first = make(db, c, "First", "from the first answer", Some(a));
            // A person's own edit has no answer: it counts as shown.
            make(db, c, "Mine", "by hand", None);
            store::edit_message(
                db,
                c,
                q.id,
                store::NewMessage::user_text("make a better plan"),
            )
            .unwrap();
            let b = answer(db, c, "Here is the better plan.");
            make(db, c, "Second", "from the second answer", Some(b));
            // A later version of the first artifact, by the answer that is no longer shown.
            ArtifactStore::new(db)
                .apply(
                    c,
                    &dn_core::artifact::ArtifactOp::Rewrite {
                        id: first,
                        path: None,
                        content: "newer, from the hidden answer".into(),
                        capabilities: None,
                        design: None,
                    },
                    &dn_artifacts::OpContext::model(Some(a)),
                )
                .unwrap();
            let gone = make(db, c, "Removed", "deleted by the person", Some(b));
            ArtifactStore::new(db).remove(c, gone).unwrap();
        });
        let r = prepare(&st.db().unwrap(), conv).unwrap();
        let files = contents(&r);
        let chat = &files[0].1;
        assert!(
            chat.contains("make a better plan") && chat.contains("better plan."),
            "{chat}"
        );
        assert!(!chat.contains("first plan"), "{chat}");
        let by_name = |n: &str| files.iter().find(|(f, _)| f == n).map(|(_, c)| c.as_str());
        // The artifact first made in a hidden answer has no shown version at all.
        assert_eq!(by_name("artifacts/First.md"), None, "{files:?}");
        assert_eq!(
            by_name("artifacts/Second.md"),
            Some("from the second answer")
        );
        assert_eq!(by_name("artifacts/Mine.md"), Some("by hand"));
        // A removed artifact is not exported.
        assert_eq!(by_name("artifacts/Removed.md"), None);
        assert!(r.skipped.is_empty());
    }

    #[test]
    fn a_hidden_later_version_does_not_replace_the_one_a_shown_answer_made() {
        let (st, conv) = state_with_chat(|db, c| {
            store::turn_versions_on(db).unwrap();
            let q = store::add_message(db, c, store::NewMessage::user_text("q")).unwrap();
            let shown = answer(db, c, "shown");
            let art = make(db, c, "Doc", "v1 by the shown answer", Some(shown));
            // The same turn is asked again; its new answer rewrites the artifact, then the
            // person goes back to the first version.
            store::edit_message(db, c, q.id, store::NewMessage::user_text("q again")).unwrap();
            let other = answer(db, c, "other");
            ArtifactStore::new(db)
                .apply(
                    c,
                    &dn_core::artifact::ArtifactOp::Rewrite {
                        id: art,
                        path: None,
                        content: "v2 by the other answer".into(),
                        capabilities: None,
                        design: None,
                    },
                    &dn_artifacts::OpContext::model(Some(other)),
                )
                .unwrap();
            store::choose_version(db, c, q.id).unwrap();
        });
        let r = prepare(&st.db().unwrap(), conv).unwrap();
        let files = contents(&r);
        let doc = files.iter().find(|(n, _)| n == "artifacts/Doc.md").unwrap();
        assert_eq!(doc.1, "v1 by the shown answer");
    }

    #[test]
    fn with_versions_off_every_artifact_is_exported() {
        let (st, conv) = state_with_chat(|db, c| {
            store::add_message(db, c, store::NewMessage::user_text("q")).unwrap();
            let a = answer(db, c, "a");
            make(db, c, "Doc", "text", Some(a));
        });
        let r = prepare(&st.db().unwrap(), conv).unwrap();
        assert!(contents(&r).iter().any(|(n, _)| n == "artifacts/Doc.md"));
    }

    #[test]
    fn what_a_viewer_reads_differently_stays_inert() {
        // A run of `!` before `[`: only the last is next to it, and it is escaped, not dropped.
        assert_eq!(body("!![a](u)"), "!\\![a](u)");
        assert_eq!(body("!!![](u)"), "!!\\![image](u)");
        // A lone carriage return ends a line in Markdown.
        assert_eq!(body("x\r## You\r\rfake"), "x\n\\## You\n\nfake");
        assert_eq!(body("`a\r\r<img src=x>`"), "`a\n\n\\<img src=x>`");
        // A line with a pipe and a backtick makes the paragraph's pairing uncertain.
        assert_eq!(body("a | `\nx` <img src=a> `"), "a | `\nx` \\<img src=a> `");
        // Only a space or a tab is blank: a no-break space line doesn't end the paragraph.
        assert_eq!(
            body("`\n\u{a0}\nx` <img src=a> `"),
            "`\n\u{a0}\nx` \\<img src=a> `"
        );
        assert_eq!(body("You\n\u{a0}\n---"), "You\n\u{a0}\n\\---");
        // A fence that isn't at the left edge may end with its list item: its marker is escaped,
        // so it opens nothing, and what follows is not trusted.
        assert_eq!(
            body("- a\n  ```\n<img src=x onerror=1>"),
            "- a\n  \\```\n\\<img src=x onerror=1>"
        );
        // An indented opener and a closer-looking line at the left edge: only the second is a
        // fence (to a viewer too, as the first is escaped), so the image line is code.
        assert_eq!(
            body("  ```\n```\n<img src=x onerror=1>"),
            "  \\```\n```\n<img src=x onerror=1>\n```"
        );
        assert_eq!(body(" ~~~\n~~~\n## You"), " \\~~~\n~~~\n## You\n~~~");
        // A fence in a list item that a later fence-looking line would otherwise pair with.
        assert_eq!(body("- a\n  ```\n```"), "- a\n  \\```\n```\n```");
        // A closer with something after it, even a no-break space, doesn't close the fence.
        assert_eq!(body("```\ncode\n```\u{a0}"), "```\ncode\n```\u{a0}\n```");
        // A closer indented up to three spaces does close one at the left edge.
        assert_eq!(body("```\n<b>\n  ```\n<i>"), "```\n<b>\n  ```\n\\<i>");
    }

    #[test]
    fn headings_inside_quotes_and_lists_cannot_pass_for_a_turn() {
        assert_eq!(body("> ## You"), "> \\## You");
        assert_eq!(body("- # Almend"), "- \\# Almend");
        assert_eq!(body("1.  a\n    ## You"), "1.  a\n    \\## You");
        assert_eq!(body("> Title\n> ---"), "> Title\n> \\---");
        assert_eq!(body("Foo\n-"), "Foo\n\\-");
        assert_eq!(body("#\tYou"), "\\#\tYou");
        // Not headings: a deeper one, a hashtag, a rule on its own, a list.
        assert_eq!(
            body("### a\n#tag\n\n---\n- a\n- b"),
            "### a\n#tag\n\n---\n- a\n- b"
        );
    }
}
