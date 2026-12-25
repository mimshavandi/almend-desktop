//! "Export chat…": a chat saved as a new folder the person picks a place for.
//!
//! The folder holds `chat.md` (the title, then each message with who wrote it and, for an answer,
//! the model and the web pages it cited) and an `artifacts/` folder with the chat's artifacts, the
//! latest version of each, written the way Artifacts › Export writes them. Only the messages shown
//! are exported: the version of an answer the person sees, not the earlier ones.
//!
//! The host shows the folder dialog and writes the files itself, so the page never holds a path.
//! Every name goes through the rules of the artifact export (`save_name`, a new folder that never
//! overwrites, nothing written outside it, no half folder left after a failure).

use crate::artifact_export::{Plan, plan, write_folder};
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
}

#[derive(Debug, Serialize)]
pub struct ChatExportResult {
    /// `saved` or `cancelled`.
    pub status: &'static str,
    /// The name of the folder the chat's own folder was made in.
    pub place: Option<String>,
    /// A name was changed to be safe (`.txt` added to a script's).
    pub made_safe: bool,
}

/// A title on one line, for a heading or a link text.
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Link text: the characters that would end it or start something else are escaped.
fn link_text(s: &str) -> String {
    let mut out = String::new();
    for c in one_line(s).chars() {
        if matches!(c, '[' | ']' | '\\' | '<' | '>' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A page the model cited is the web's word: only http and https are links, anything else is
/// shown as text, so an exported file never carries a `javascript:` or `file:` link.
fn cited_link(title: &str, url: &str) -> String {
    let url = url.trim();
    let title = if title.trim().is_empty() { url } else { title };
    let ok = (url.starts_with("https://") || url.starts_with("http://"))
        && !url
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '<' || c == '>');
    if ok {
        format!("[{}](<{url}>)", link_text(title))
    } else {
        format!("{} ({})", one_line(title), one_line(url))
    }
}

fn who(m: &StoredMessage) -> Option<String> {
    match m.role {
        Role::User => Some("You".to_string()),
        Role::Assistant => Some(match m.model.as_deref() {
            Some(model) if !model.is_empty() => format!("Almend · {}", one_line(model)),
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
) -> String {
    let title = one_line(&conv.title);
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
            out.push_str(text.trim_end());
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
            let title = one_line(title);
            out.push_str(&format!(
                "- [{}](<{path}>)\n",
                link_text(if title.is_empty() { "Untitled" } else { &title })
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

/// The folder's name and files for a chat.
pub fn render(
    conv: &Conversation,
    messages: &[StoredMessage],
    artifacts: Vec<ArtifactOut>,
) -> IpcResult<Rendered> {
    let mut files: Vec<(String, Vec<u8>)> = vec![];
    let mut listed: Vec<(String, String)> = vec![];
    let mut taken = HashSet::new();
    for a in artifacts {
        match a.plan {
            Plan::File { name, bytes } => {
                let name = free_name(&mut taken, &name, true);
                listed.push((a.title, format!("artifacts/{name}")));
                files.push((format!("artifacts/{name}"), bytes));
            }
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
            markdown(conv, messages, &listed).into_bytes(),
        ),
    );
    let stem = if conv.title.trim().is_empty() {
        "Chat".to_string()
    } else {
        crate::artifact_export::stem(&conv.title, &ArtifactType::Markdown)
    };
    let folder = save_name(&stem)
        .map(|s| s.name)
        .map_err(|e| IpcError::invalid(format!("That name can't be saved: {e:?}.")))?;
    Ok(Rendered { folder, files })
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
        for summary in arts
            .list(conversation_id)
            .map_err(crate::artifacts::store_error)?
        {
            let a = arts
                .get(summary.id)
                .map_err(crate::artifacts::store_error)?;
            out.push(ArtifactOut {
                title: a.title.clone(),
                plan: plan(&a, None)?,
            });
        }
        render(&conv, &messages, out)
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
        });
    };
    let place = parent.file_name().map(|n| n.to_string_lossy().into_owned());
    let made_safe = tauri::async_runtime::spawn_blocking(move || {
        write_folder(&parent, &rendered.folder, &rendered.files)
    })
    .await
    .map_err(|_| IpcError::new("failed", "Something went wrong. Try again."))??;
    Ok(ChatExportResult {
        status: "saved",
        place,
        made_safe,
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
        );
        assert!(md.starts_with("# Trip plans\n"), "{md}");
        assert!(md.contains("\n## You\n\nWhere?\n"));
        assert!(md.contains("\n## Almend · byok:anthropic:claude-sonnet-5-5\n\nLisbon."));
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
        let md = markdown(&conv("T"), &[stopped, failed], &[]);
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
        let md = markdown(&conv("T"), &[m], &[]);
        assert!(
            md.contains("- [A \\[bad\\] title](<https://a.example/p?q=1>)"),
            "{md}"
        );
        assert!(md.contains("- Click (javascript:alert(1))"), "{md}");
        assert!(
            md.contains("- file:///etc/passwd (file:///etc/passwd)"),
            "{md}"
        );
        assert!(md.contains("- Space (https://a.example/ x)"), "{md}");
        assert!(!md.contains("](<javascript"));
        assert!(!md.contains("](<file"));
    }

    #[test]
    fn images_are_counted_not_dropped_silently() {
        let mut m = msg(Role::User, "look");
        m.content.push(ContentPart::Image {
            attachment_id: "a".into(),
            mime_type: "image/png".into(),
        });
        let md = markdown(&conv("T"), &[m], &[]);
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
        for (title, want) in [("", "Chat"), ("   ", "Chat"), ("a/b:c", "a-b-c")] {
            let r = render(&conv(title), &[msg(Role::User, "x")], vec![]).unwrap();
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
