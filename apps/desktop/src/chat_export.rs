//! "Export chat…": a chat saved as a new folder the person picks a place for.
//!
//! The folder holds `chat.md` (the title, then each message with who wrote it and, for an answer,
//! the model and the web pages it cited) and an `artifacts/` folder with the chat's artifacts, the
//! latest version of each, written the way Artifacts › Export writes them. Only the messages shown
//! are exported: the version of an answer the person sees, not the earlier ones.
//!
//! Titles, model names and cited addresses are written as plain text (no markup of their own).
//! The text of a message is written as it is, as the chat shows it: it is the chat's own record,
//! so its Markdown, including any heading a message contains, is kept.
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
use dn_core::artifact::ArtifactType;
use dn_core::chat::{ContentPart, Role};
use dn_store::chat::{self as store, Conversation, MessageStatus, StoredMessage};
use serde::Serialize;
use std::collections::HashSet;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

/// One artifact as it is written: a file, or a folder of files, under `artifacts/`.
pub struct ArtifactOut {
    pub title: String,
    pub plan: Plan,
}

/// What to write: the folder's name and its files (relative `/` paths).
#[derive(Debug, PartialEq, Eq)]
pub struct Rendered {
    pub folder: String,
    pub files: Vec<(String, Vec<u8>)>,
    /// Titles of the artifacts that were left out.
    pub skipped: Vec<String>,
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

/// Text from outside (a title, a page's address) as plain words: every punctuation mark is
/// escaped, so it can't start a link, an image, a tag or any other markup.
fn plain(s: &str) -> String {
    let mut out = String::new();
    for c in one_line(s).chars() {
        if c.is_ascii_punctuation() {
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
        (true, true) => format!("[{}](<{url}>)", plain(url)),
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

/// Message text with its code fence closed: a stopped answer often ends inside one, and an open
/// fence would turn everything after it into code. Fences are read as CommonMark does: up to three
/// spaces of indent, three or more of one character, a closer of the same character, at least as
/// long and with nothing after it.
fn closed_fences(text: &str) -> String {
    let mut out = text.trim_end().to_string();
    let mut open: Option<(char, usize)> = None;
    for line in out.lines() {
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if indent > 3 {
            continue;
        }
        let rest = &line[indent..];
        let Some(c) = rest.chars().next().filter(|c| matches!(c, '`' | '~')) else {
            continue;
        };
        let run = rest.chars().take_while(|x| *x == c).count();
        if run < 3 {
            continue;
        }
        let info = &rest[run..];
        match open {
            Some((oc, ol)) if oc == c && run >= ol && info.trim().is_empty() => open = None,
            Some(_) => {}
            None if c == '`' && info.contains('`') => {}
            None => open = Some((c, run)),
        }
    }
    if let Some((c, len)) = open {
        out.push('\n');
        out.extend(std::iter::repeat_n(c, len));
    }
    out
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
    skipped: &[String],
) -> String {
    let title = plain(&conv.title);
    let mut out = format!("# {}\n", if title.is_empty() { "Chat" } else { &title });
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
        if !text.trim().is_empty() {
            out.push_str(&closed_fences(&text));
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
        out.push_str("A file in each of these can't be saved or read:\n\n");
        for title in skipped {
            let title = plain(title);
            out.push_str(&format!(
                "- {}\n",
                if title.is_empty() { "Untitled" } else { &title }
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

/// The files can be written together: the check `write_folder` makes, so the two can't differ.
fn savable(files: &[(String, Vec<u8>)]) -> bool {
    check_names(files).is_ok()
}

/// The folder's name and files for a chat. An artifact one of whose file names can't be saved is
/// left out and listed in `chat.md`, so one odd file doesn't lose the chat; `unreadable` are the
/// ones that could not be read at all.
pub fn render(
    conv: &Conversation,
    messages: &[StoredMessage],
    artifacts: Vec<ArtifactOut>,
    unreadable: Vec<String>,
) -> IpcResult<Rendered> {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut listed: Vec<(String, String)> = vec![];
    let mut skipped = unreadable;
    let mut taken = HashSet::new();
    for a in artifacts {
        match a.plan {
            Plan::File { name, .. } if !savable(&[(name.clone(), vec![])]) => skipped.push(a.title),
            Plan::File { name, bytes } => {
                let name = free_name(&mut taken, &name, true);
                listed.push((a.title, format!("artifacts/{name}")));
                files.push((format!("artifacts/{name}"), bytes));
            }
            Plan::Folder { files: inner, .. } if !savable(&inner) => skipped.push(a.title),
            Plan::Folder { name, files: inner } => {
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

/// Saves the chat into a new folder inside a place the person picks.
#[tauri::command]
pub async fn export_chat(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    conversation_id: Id,
) -> IpcResult<ChatExportResult> {
    let rendered = crate::commands::blocking(&state, move |s| {
        let db = s.db()?;
        let conv = store::get_conversation(&db, conversation_id)?;
        let messages = store::list_messages(&db, conversation_id)?;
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
        let arts = ArtifactStore::new(&db);
        let mut out = vec![];
        let mut unreadable = vec![];
        for summary in arts
            .list(conversation_id)
            .map_err(crate::artifacts::store_error)?
        {
            // One artifact that can't be read is left out and said so, not the whole export lost.
            let Ok(a) = arts.get(summary.id) else {
                unreadable.push(summary.title);
                continue;
            };
            match plan(&a, None) {
                Ok(p) => out.push(ArtifactOut {
                    title: a.title.clone(),
                    plan: p,
                }),
                // A damaged file of one artifact: it is left out and said so.
                Err(_) => unreadable.push(a.title.clone()),
            }
        }
        render(&conv, &messages, out, unreadable)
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
        assert!(md.contains("## Not a heading of ours"));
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
            assert!(!l.contains("javascript:"), "{line}");
        }
        // The chat's title is a plain heading too.
        let heading = live(md.lines().next().unwrap());
        assert!(!heading.contains(['[', '(', '*']), "{md}");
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
            md.contains("- [https\\:\\/\\/a\\.example\\/](<https://a.example/>)"),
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
            assert_eq!(r.skipped, ["App"]);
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
            vec!["Damaged".into()],
        )
        .unwrap();
        assert_eq!(r.skipped, ["Damaged", "App"]);
        let names: Vec<&str> = r.files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["chat.md", "artifacts/fine.md"]);
        let md = String::from_utf8(r.files[0].1.clone()).unwrap();
        assert!(md.contains("## Artifacts not exported"));
        assert!(md.contains("- Damaged\n") && md.contains("- App\n"), "{md}");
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
}
