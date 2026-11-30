//! `cargo run -p xtask-unsafe` from the repository root: exits 1 and names every problem.

use std::path::{Path, PathBuf};
use xtask_unsafe::{config_problems, manifest_problems, source_problems, workspace_problems};

/// Every file of the repository, with what's skipped kept narrow: `.git` and the build
/// folders (`target`, `target-*`) at the root only, and a `node_modules` only where it sits
/// next to a `package.json` (an npm project's). A symlink anywhere is reported, never
/// followed or skipped.
fn walk(root: &Path, dir: &Path, out: &mut Vec<PathBuf>, problems: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        problems.push(format!("{}: can't be read", rel(root, dir)));
        return;
    };
    for e in entries {
        let Ok(e) = e else {
            problems.push(format!("{}: an entry can't be read", rel(root, dir)));
            continue;
        };
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if dir == root && (name == ".git" || name == "target" || name.starts_with("target-")) {
            continue;
        }
        if name == "node_modules" && dir.join("package.json").is_file() {
            continue;
        }
        match e.file_type() {
            Ok(t) if t.is_symlink() => problems.push(format!(
                "{}: a symlink; this check reads only plain files and folders",
                rel(root, &p)
            )),
            Ok(t) if t.is_dir() => walk(root, &p, out, problems),
            Ok(t) if t.is_file() => out.push(p),
            _ => problems.push(format!("{}: not a plain file or folder", rel(root, &p))),
        }
    }
}

fn rel(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
}

fn main() {
    let root = std::env::current_dir().expect("the working directory");
    if !root.join("Cargo.toml").is_file() || !root.join("crates").is_dir() {
        eprintln!("run from the repository root");
        std::process::exit(2);
    }
    let mut problems = vec![];
    match std::fs::read_to_string(root.join("Cargo.toml")) {
        Ok(t) => problems.extend(workspace_problems(&t)),
        Err(e) => problems.push(format!("Cargo.toml: {e}")),
    }
    let mut files = vec![];
    walk(&root, &root, &mut files, &mut problems);
    files.sort();
    let mut crates = 0;
    for f in &files {
        let r = rel(&root, f);
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let parent_is_cargo = f
            .parent()
            .and_then(|p| p.file_name())
            .is_some_and(|n| n == ".cargo");
        let read = || std::fs::read_to_string(f);
        if parent_is_cargo && (name == "config" || name == "config.toml") {
            match read() {
                Ok(t) => problems.extend(config_problems(&r, &t)),
                Err(e) => problems.push(format!("{r}: {e}")),
            }
            continue;
        }
        // Every crate manifest and every Rust file in the repository, wherever it is: a
        // path dependency can make any folder a workspace member.
        if name == "Cargo.toml" && r != "Cargo.toml" {
            crates += 1;
            let dir = r.trim_end_matches("/Cargo.toml");
            match read() {
                Ok(t) => problems.extend(manifest_problems(dir, &t)),
                Err(e) => problems.push(format!("{r}: {e}")),
            }
        } else if name.ends_with(".rs") {
            match read() {
                Ok(t) => problems.extend(source_problems(&r, &t)),
                Err(e) => problems.push(format!("{r}: {e}")),
            }
        }
    }
    if !problems.is_empty() {
        println!("Unsafe-code check failed:");
        for p in &problems {
            println!("  {p}");
        }
        std::process::exit(1);
    }
    println!(
        "unsafe-code check: ok ({crates} crates, {} files)",
        files.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xtask-unsafe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    #[cfg(unix)]
    fn symlinks_are_reported_and_skips_stay_narrow() {
        let root = tmp("walk");
        let src = root.join("crates/dn-mobile/src");
        std::fs::create_dir_all(src.join("target")).unwrap();
        std::fs::create_dir_all(src.join("node_modules")).unwrap();
        std::fs::write(src.join("target/mod.rs"), "fn f() {}").unwrap();
        std::fs::write(src.join("node_modules/mod.rs"), "fn f() {}").unwrap();
        std::fs::write(root.join("evil.txt"), "x").unwrap();
        std::os::unix::fs::symlink(root.join("evil.txt"), src.join("evil.rs")).unwrap();
        std::fs::create_dir_all(root.join(".cargo")).unwrap();
        std::os::unix::fs::symlink(root.join("evil.txt"), root.join(".cargo/config.toml")).unwrap();
        // An npm project's node_modules and the root build folder are skipped.
        std::fs::create_dir_all(root.join("ui/node_modules/x")).unwrap();
        std::fs::write(root.join("ui/package.json"), "{}").unwrap();
        std::fs::write(root.join("ui/node_modules/x/a.rs"), "fn f() {}").unwrap();
        std::fs::create_dir_all(root.join("target-hotfix")).unwrap();
        std::fs::write(root.join("target-hotfix/b.rs"), "fn f() {}").unwrap();
        let (mut files, mut problems) = (vec![], vec![]);
        walk(&root, &root, &mut files, &mut problems);
        let names: Vec<String> = files.iter().map(|f| rel(&root, f)).collect();
        assert!(
            names.contains(&"crates/dn-mobile/src/target/mod.rs".to_string()),
            "{names:?}"
        );
        assert!(
            names.contains(&"crates/dn-mobile/src/node_modules/mod.rs".to_string()),
            "{names:?}"
        );
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with("ui/node_modules") || n.starts_with("target-")),
            "{names:?}"
        );
        assert_eq!(problems.len(), 2, "both symlinks: {problems:?}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
