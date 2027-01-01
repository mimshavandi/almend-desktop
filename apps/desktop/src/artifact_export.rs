//! "Export" in the Artifacts library: one artifact saved to a place the person picks.
//!
//! The host shows the native dialog and writes the file itself, so the page never holds a path.
//! A one-file artifact becomes one file named after its title, with the type's extension. A
//! multi-file artifact becomes a new folder inside the folder the person picks (no zip: that
//! would need a new dependency). Every name goes through [`save_name`], the rule that already
//! protects `files.save`: only letters, digits and a few signs, no device names, and a name that
//! ends like a program or script gets `.txt` added, and the result says so.
//!
//! Saving is the person's own action on their own artifact, so unlike `files.save` (a script's
//! request) it asks nothing before the dialog.

use crate::artifact_files::{save_name, write_marked};
use crate::commands::AppStateRef;
use crate::error::{IpcError, IpcResult};
use dn_artifacts::ArtifactStore;
use dn_core::Id;
use dn_core::artifact::{Artifact, ArtifactType, FileBody};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

/// Longest name stem made from a title (characters), so the extension fits the name limit.
const MAX_STEM: usize = 80;

/// What to write.
#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// One file; `name` is the suggestion for the dialog.
    File { name: String, bytes: Vec<u8> },
    /// A new folder named `name` holding `files` (relative `/` paths).
    Folder {
        name: String,
        files: Vec<(String, Vec<u8>)>,
    },
}

#[derive(Debug, Serialize)]
pub struct ExportResult {
    pub status: &'static str,
    /// A name was changed to be safe (`.txt` added to a script's).
    pub made_safe: bool,
}

/// The extension a type is saved with. A code artifact's language is the model's word, so only
/// the ones listed give their own; the rest are plain text.
pub fn extension(t: &ArtifactType) -> &'static str {
    match t {
        ArtifactType::Html => "html",
        ArtifactType::React => "tsx",
        ArtifactType::Svg => "svg",
        ArtifactType::Mermaid => "mmd",
        ArtifactType::Markdown => "md",
        ArtifactType::Doc | ArtifactType::Slides | ArtifactType::Sheet => "json",
        ArtifactType::Code { language } => match language.trim().to_lowercase().as_str() {
            "rust" | "rs" => "rs",
            "python" | "py" => "py",
            "javascript" | "js" => "js",
            "typescript" | "ts" => "ts",
            "tsx" => "tsx",
            "jsx" => "jsx",
            "json" => "json",
            "css" => "css",
            "html" => "html",
            "go" => "go",
            "java" => "java",
            "c" => "c",
            "cpp" | "c++" => "cpp",
            "csharp" | "c#" => "cs",
            "ruby" | "rb" => "rb",
            "php" => "php",
            "swift" => "swift",
            "kotlin" => "kt",
            "sql" => "sql",
            "yaml" | "yml" => "yaml",
            "toml" => "toml",
            "xml" => "xml",
            "bash" | "sh" | "shell" | "zsh" => "sh",
            "markdown" | "md" => "md",
            _ => "txt",
        },
    }
}

/// A title as a file name stem: letters, digits and ` -_()` kept, anything else a `-`, runs of
/// spaces and dashes folded, no leading dot, no ending dot or space. The type's name when
/// nothing is left.
pub fn stem(title: &str, t: &ArtifactType) -> String {
    let mut s = String::new();
    for c in title.trim().chars() {
        let c = if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '(' | ')') {
            c
        } else {
            '-'
        };
        if matches!(c, ' ' | '-') && s.ends_with(c) {
            continue;
        }
        s.push(c);
    }
    let s: String = s.chars().take(MAX_STEM).collect();
    let s = s
        .trim_matches(|c: char| matches!(c, ' ' | '-' | '.'))
        .to_string();
    if s.is_empty() {
        dn_artifacts::type_name(t).to_string()
    } else {
        s
    }
}

/// What to write for `version` (the latest when none).
pub fn plan(a: &Artifact, version: Option<u32>) -> IpcResult<Plan> {
    let v = match version {
        Some(n) => a.versions.iter().find(|v| v.n == n),
        None => a.latest(),
    }
    .ok_or_else(|| IpcError::new("not_found", "That version isn't there."))?;
    let stem = stem(&a.title, &a.artifact_type);
    if v.files.is_empty() {
        let name = safe(&format!("{stem}.{}", extension(&a.artifact_type))).or_else(|_| {
            safe(&format!(
                "{}.txt",
                dn_artifacts::type_name(&a.artifact_type)
            ))
        })?;
        return Ok(Plan::File {
            name: name.0,
            bytes: v.content.clone().into_bytes(),
        });
    }
    let mut files = Vec::with_capacity(v.files.len());
    for f in &v.files {
        let bytes = match &f.body {
            FileBody::Text(t) => t.clone().into_bytes(),
            FileBody::Base64(b) => {
                use base64::Engine as _;
                base64::engine::general_purpose::STANDARD
                    .decode(b)
                    .map_err(|_| IpcError::new("storage", "A file of this artifact is damaged."))?
            }
        };
        files.push((f.path.clone(), bytes));
    }
    Ok(Plan::Folder {
        name: safe(&stem)
            .or_else(|_| safe(dn_artifacts::type_name(&a.artifact_type)))?
            .0,
        files,
    })
}

/// A name that passes [`save_name`], and whether it had to change.
fn safe(name: &str) -> IpcResult<(String, bool)> {
    save_name(name)
        .map(|s| (s.name, s.made_safe))
        .map_err(|e| IpcError::invalid(format!("That name can't be saved: {e:?}.")))
}

/// Writes `files` under a new folder `name` inside `parent`. The folder is new: an existing one
/// of that name is never written into (`name 2`, `name 3` …). Returns whether a file name was
/// made safe. Every part of a path is checked first, so nothing is written outside the folder.
pub fn write_folder(parent: &Path, name: &str, files: &[(String, Vec<u8>)]) -> IpcResult<bool> {
    let (checked, made_safe) = check_names(files)?;
    write_checked(parent, name, checked, made_safe)
}

/// Paths as they will be written, with their bytes.
pub type Checked<'a> = Vec<(PathBuf, &'a [u8])>;

/// What `write_folder` checks before it writes anything: every part of every path can be saved
/// (as itself or made safe), and no two files land on one name. Returns the paths as they will
/// be written and whether a name was made safe.
pub fn check_names(files: &[(String, Vec<u8>)]) -> IpcResult<(Checked<'_>, bool)> {
    let mut checked: Vec<(PathBuf, &[u8])> = Vec::with_capacity(files.len());
    let mut made_safe = false;
    for (path, bytes) in files {
        let mut rel = PathBuf::new();
        for part in path.split('/') {
            if part.is_empty() || part == "." || part == ".." {
                return Err(IpcError::invalid(format!(
                    "`{path}` isn't a path it can save."
                )));
            }
            let (part, changed) = safe(part)?;
            made_safe |= changed;
            rel.push(part);
        }
        checked.push((rel, bytes));
    }
    // Two files that would land on one name (a different case on a disk that ignores case, or
    // `run.sh` and `run.sh.txt` once `.txt` is added), or a file that is also a folder: refuse
    // before anything is written, so nothing is silently overwritten and no half folder is left.
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    let keys: Vec<String> = checked.iter().map(|(p, _)| key(p)).collect();
    for (i, k) in keys.iter().enumerate() {
        for other in &keys[..i] {
            let sep = std::path::MAIN_SEPARATOR;
            if k == other
                || k.starts_with(&format!("{other}{sep}"))
                || other.starts_with(&format!("{k}{sep}"))
            {
                return Err(IpcError::invalid(
                    "Two of its files would be saved under the same name.",
                ));
            }
        }
    }
    Ok((checked, made_safe))
}

fn write_checked(
    parent: &Path,
    name: &str,
    checked: Vec<(PathBuf, &[u8])>,
    made_safe: bool,
) -> IpcResult<bool> {
    let failed = |e: std::io::Error| {
        tracing::warn!("artifact export failed: {e}");
        IpcError::new("failed", "Couldn't save the files there.")
    };
    // `create_dir` fails when the name is taken, so the folder is ours and new.
    let mut root = None;
    for n in 1..=99u32 {
        let candidate = parent.join(if n == 1 {
            name.to_string()
        } else {
            format!("{name} {n}")
        });
        match std::fs::create_dir(&candidate) {
            Ok(()) => {
                root = Some(candidate);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(e)),
        }
    }
    let root =
        root.ok_or_else(|| IpcError::new("failed", "That folder is full of names like this one."))?;
    let written = (|| {
        for (rel, bytes) in checked {
            let target = root.join(&rel);
            if let Some(dir) = target.parent() {
                std::fs::create_dir_all(dir).map_err(failed)?;
            }
            write_marked(&target, bytes).map_err(|e| {
                tracing::warn!("artifact export failed: {}", e.message);
                IpcError::new("failed", "Couldn't save the files there.")
            })?;
        }
        Ok(())
    })();
    if let Err(e) = written {
        // No half folder: the one made here goes again.
        let _ = std::fs::remove_dir_all(&root);
        return Err(e);
    }
    Ok(made_safe)
}

/// Exports an artifact (`version`, the latest when none) to a place the person picks.
#[tauri::command]
pub async fn export_artifact(
    app: tauri::AppHandle,
    state: AppStateRef<'_>,
    conversation_id: Id,
    artifact_id: Id,
    version: Option<u32>,
) -> IpcResult<ExportResult> {
    let plan = crate::commands::blocking(&state, move |s| {
        let db = s.db()?;
        let store = ArtifactStore::new(&db);
        if !store
            .exists_in(artifact_id, conversation_id)
            .map_err(crate::artifacts::store_error)?
        {
            return Err(IpcError::new(
                "not_found",
                "That artifact isn't in this chat.",
            ));
        }
        let a = store
            .get(artifact_id)
            .map_err(crate::artifacts::store_error)?;
        plan(&a, version)
    })
    .await?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let main = app.get_webview_window("main");
    match &plan {
        Plan::File { name, .. } => {
            let mut d = app.dialog().file().set_file_name(name);
            if let Some(w) = &main {
                d = d.set_parent(w);
            }
            d.save_file(move |p| {
                let _ = tx.send(p);
            });
        }
        Plan::Folder { .. } => {
            let mut d = app.dialog().file();
            if let Some(w) = &main {
                d = d.set_parent(w);
            }
            d.pick_folder(move |p| {
                let _ = tx.send(p);
            });
        }
    }
    let Some(path) = rx.await.ok().flatten().and_then(|p| p.into_path().ok()) else {
        return Ok(ExportResult {
            status: "cancelled",
            made_safe: false,
        });
    };
    let made_safe = tauri::async_runtime::spawn_blocking(move || match plan {
        Plan::File { bytes, .. } => {
            // The person typed the final name in the dialog: it is theirs.
            write_marked(&path, &bytes).map(|()| false).map_err(|e| {
                tracing::warn!("artifact export failed: {}", e.message);
                IpcError::new("failed", "Couldn't save the file there.")
            })
        }
        Plan::Folder { name, files } => write_folder(&path, &name, &files),
    })
    .await
    .map_err(|_| IpcError::new("failed", "Something went wrong. Try again."))??;
    Ok(ExportResult {
        status: "saved",
        made_safe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_core::artifact::{ArtifactFile, ArtifactVersion, Author};

    fn artifact(
        ty: ArtifactType,
        title: &str,
        content: &str,
        files: Vec<ArtifactFile>,
    ) -> Artifact {
        Artifact {
            id: Id::new(),
            conversation_id: Id::new(),
            artifact_type: ty,
            title: title.into(),
            versions: vec![ArtifactVersion {
                n: 1,
                content: content.into(),
                files,
                design: None,
                capabilities: vec![],
                author: Author::User,
                parent_n: None,
                message_id: None,
                created_at: "2026-01-01T00:00:00.000Z".into(),
            }],
        }
    }

    fn text(path: &str, body: &str) -> ArtifactFile {
        ArtifactFile {
            path: path.into(),
            body: FileBody::Text(body.into()),
        }
    }

    #[test]
    fn a_title_becomes_a_safe_stem_and_the_type_gives_the_extension() {
        let t = ArtifactType::Markdown;
        assert_eq!(stem("Q1 plan: draft/2", &t), "Q1 plan- draft-2");
        assert_eq!(stem("../../etc/passwd", &t), "etc-passwd");
        assert_eq!(stem("  ..hidden.  ", &t), "hidden");
        assert_eq!(stem("???", &t), "Document", "nothing left: the type's name");
        assert_eq!(stem(&"é".repeat(300), &t).chars().count(), MAX_STEM);
        let code = |l: &str| ArtifactType::Code { language: l.into() };
        assert_eq!(extension(&code("Rust")), "rs");
        assert_eq!(
            extension(&code("../../x")),
            "txt",
            "a made-up language is text"
        );
        assert_eq!(extension(&ArtifactType::Html), "html");
        assert_eq!(extension(&ArtifactType::Doc), "json");
    }

    #[test]
    fn a_single_file_is_named_after_its_title() {
        let a = artifact(ArtifactType::Html, "My page", "<p>x</p>", vec![]);
        assert_eq!(
            plan(&a, None).unwrap(),
            Plan::File {
                name: "My page.html".into(),
                bytes: b"<p>x</p>".to_vec()
            }
        );
        assert_eq!(plan(&a, Some(2)).unwrap_err().code, "not_found");
        // A script's language gets .txt added, as `files.save` does.
        let sh = artifact(
            ArtifactType::Code {
                language: "bash".into(),
            },
            "Backup",
            "echo hi",
            vec![],
        );
        let Plan::File { name, .. } = plan(&sh, None).unwrap() else {
            panic!("a file")
        };
        assert_eq!(name, "Backup.sh.txt");
    }

    #[test]
    fn many_files_become_a_folder_with_binary_files_decoded() {
        let a = artifact(
            ArtifactType::React,
            "Todo app",
            "",
            vec![
                text("index.tsx", "export default () => null"),
                ArtifactFile {
                    path: "img/dot.png".into(),
                    body: FileBody::Base64("AQID".into()),
                },
            ],
        );
        let Plan::Folder { name, files } = plan(&a, None).unwrap() else {
            panic!("a folder")
        };
        assert_eq!(name, "Todo app");
        assert_eq!(files[1], ("img/dot.png".into(), vec![1, 2, 3]));
        let bad = artifact(
            ArtifactType::React,
            "x",
            "",
            vec![ArtifactFile {
                path: "a.png".into(),
                body: FileBody::Base64("!!!".into()),
            }],
        );
        assert_eq!(plan(&bad, None).unwrap_err().code, "storage");
    }

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("almend-export-{}", Id::new()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_folder_is_new_each_time_and_holds_the_files() {
        let parent = temp();
        let files = vec![
            ("index.tsx".to_string(), b"a".to_vec()),
            ("lib/util.ts".to_string(), b"b".to_vec()),
        ];
        assert!(!write_folder(&parent, "App", &files).unwrap());
        assert!(!write_folder(&parent, "App", &files).unwrap());
        assert_eq!(std::fs::read(parent.join("App/lib/util.ts")).unwrap(), b"b");
        assert_eq!(std::fs::read(parent.join("App 2/index.tsx")).unwrap(), b"a");
        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn a_script_in_a_folder_gets_txt_and_says_so() {
        let parent = temp();
        let files = vec![("run.sh".to_string(), b"echo".to_vec())];
        assert!(write_folder(&parent, "Tool", &files).unwrap());
        assert!(parent.join("Tool/run.sh.txt").exists());
        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn names_that_collide_are_refused_before_anything_is_written() {
        let parent = temp();
        for pair in [
            ("README.md", "readme.md"),
            ("run.sh", "run.sh.txt"),
            ("a", "a/b"),
        ] {
            let files = vec![
                (pair.0.to_string(), b"1".to_vec()),
                (pair.1.to_string(), b"2".to_vec()),
            ];
            let e = write_folder(&parent, "App", &files).unwrap_err();
            assert_eq!(e.code, "invalid_input", "{pair:?}");
        }
        assert_eq!(std::fs::read_dir(&parent).unwrap().count(), 0);
        std::fs::remove_dir_all(&parent).unwrap();
    }

    #[test]
    fn a_path_that_leaves_the_folder_writes_nothing() {
        let parent = temp();
        for bad in [
            "../evil.txt",
            "a/../../evil.txt",
            "/abs.txt",
            "a//b.txt",
            "./x.txt",
            "con.txt",
            "a\\b.txt",
        ] {
            let files = vec![(bad.to_string(), b"x".to_vec())];
            assert!(write_folder(&parent, "App", &files).is_err(), "{bad}");
        }
        assert_eq!(
            std::fs::read_dir(&parent).unwrap().count(),
            0,
            "not even the folder"
        );
        std::fs::remove_dir_all(&parent).unwrap();
    }
}
