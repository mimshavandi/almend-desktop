//! `cargo run -p xtask-unsafe` from the repository root: exits 1 and names every problem.
//!
//! The files checked are the ones git tracks (`git ls-files`): exactly what CI checks out
//! and builds, with no skip rules of this tool's own to hide behind. A symlink or a
//! submodule is reported, never followed.

use std::path::Path;
use xtask_unsafe::{
    config_problems, manifest_problems_in, source_problems, toolchain_problems, workspace_problems,
};

/// Every tracked path with its git mode, or why they can't be listed.
fn tracked(root: &Path) -> Result<Vec<(String, String)>, String> {
    let out = std::process::Command::new("git")
        .args(["ls-files", "-s", "-z", "--full-name"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git ls-files failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let text = String::from_utf8(out.stdout).map_err(|_| "git ls-files: a path isn't UTF-8")?;
    text.split('\0')
        .filter(|e| !e.is_empty())
        .map(|e| {
            // `<mode> <object> <stage>\t<path>`
            let (meta, path) = e
                .split_once('\t')
                .ok_or("git ls-files: unexpected output")?;
            let mode = meta.split(' ').next().unwrap_or("").to_string();
            Ok((mode, path.to_string()))
        })
        .collect()
}

/// The problems in the repository at `root`, with how many manifests and files it read.
fn check(root: &Path) -> (Vec<String>, usize, usize) {
    let mut problems = vec![];
    let workspace = match std::fs::read_to_string(root.join("Cargo.toml")) {
        Ok(t) => {
            problems.extend(workspace_problems(&t));
            t.parse::<toml::Table>().ok()
        }
        Err(e) => {
            problems.push(format!("Cargo.toml: {e}"));
            None
        }
    };
    let files = match tracked(root) {
        Ok(f) => f,
        Err(e) => return (vec![e], 0, 0),
    };
    let mut crates = 0;
    for (mode, r) in &files {
        match mode.as_str() {
            "120000" => {
                problems.push(format!("{r}: a symlink; this check reads only plain files"));
                continue;
            }
            "160000" => {
                problems.push(format!("{r}: a submodule; this check can't read it"));
                continue;
            }
            _ => {}
        }
        let name = r.rsplit('/').next().unwrap_or(r);
        // Case-insensitive file systems (macOS, Windows) compile `evil.RS` and read
        // `CARGO.TOML`: match names without case, and refuse any spelling but the usual.
        let lower = name.to_ascii_lowercase();
        let parent_lower = r.split('/').rev().nth(1).map(|d| d.to_ascii_lowercase());
        let config = parent_lower.as_deref() == Some(".cargo")
            && (lower == "config" || lower == "config.toml");
        let manifest = lower == "cargo.toml" && !r.eq_ignore_ascii_case("cargo.toml");
        let source = lower.ends_with(".rs");
        // rustup reads either name in the working directory and every parent.
        let toolchain = lower == "rust-toolchain" || lower == "rust-toolchain.toml";
        if toolchain {
            // Refused anywhere but the root, in any letter case; the root's is read below.
            if r != "rust-toolchain.toml" {
                problems.extend(toolchain_problems(r, ""));
                continue;
            }
        } else if !(config || manifest || source) {
            continue;
        }
        let usual = if toolchain {
            true
        } else if config {
            r.split('/').rev().nth(1) == Some(".cargo")
                && (name == "config" || name == "config.toml")
        } else if manifest {
            name == "Cargo.toml"
        } else {
            name.ends_with(".rs")
        };
        if !usual {
            problems.push(format!(
                "{r}: spelled with other letter case; case-insensitive file systems would build it"
            ));
        }
        let path = root.join(r);
        // Not a symlink on disk either (the checkout can differ from git's mode).
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            problems.push(format!("{r}: a symlink on disk"));
            continue;
        }
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                problems.push(format!("{r}: {e}"));
                continue;
            }
        };
        if toolchain {
            problems.extend(toolchain_problems(r, &text));
        } else if config {
            problems.extend(config_problems(r, &text));
        } else if manifest {
            crates += 1;
            let dir = r.trim_end_matches("/Cargo.toml");
            problems.extend(manifest_problems_in(dir, &text, workspace.as_ref()));
        } else {
            problems.extend(source_problems(r, &text));
        }
    }
    (problems, crates, files.len())
}

fn main() {
    let root = std::env::current_dir().expect("the working directory");
    if !root.join("Cargo.toml").is_file() || !root.join("crates").is_dir() {
        eprintln!("run from the repository root");
        std::process::exit(2);
    }
    let (problems, crates, files) = check(&root);
    if !problems.is_empty() {
        println!("Unsafe-code check failed:");
        for p in &problems {
            println!("  {p}");
        }
        std::process::exit(1);
    }
    println!("unsafe-code check: ok ({crates} crates, {files} tracked files)");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(root)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(ok, "git {args:?}");
    }

    #[test]
    #[cfg(unix)]
    fn tracked_symlinks_are_reported_and_untracked_files_ignored() {
        let root = std::env::temp_dir().join(format!("xtask-unsafe-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/dn-mobile/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        )
        .unwrap();
        std::fs::write(root.join("evil.txt"), "x").unwrap();
        std::os::unix::fs::symlink(
            root.join("evil.txt"),
            root.join("crates/dn-mobile/src/evil.rs"),
        )
        .unwrap();
        git(&root, &["init", "-q"]);
        git(
            &root,
            &["add", "Cargo.toml", "crates/dn-mobile/src/evil.rs"],
        );
        let (problems, _, files) = check(&root);
        assert_eq!(files, 2);
        assert!(
            problems.iter().any(|p| p.contains("evil.rs: a symlink")),
            "{problems:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn toolchain_files_and_nested_cargo_configs_are_read() {
        let root = std::env::temp_dir().join(format!("xtask-unsafe-tc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/dn-sync/.cargo")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = []\n[workspace.package]\nedition = \"2024\"\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"stable\"\ncomponents = [\"rustfmt\", \"clippy\"]\n",
        )
        .unwrap();
        git(&root, &["init", "-q"]);
        git(&root, &["add", "Cargo.toml", "rust-toolchain.toml"]);
        let (problems, _, _) = check(&root);
        assert!(problems.is_empty(), "{problems:?}");
        std::fs::write(
            root.join("rust-toolchain.toml"),
            "[toolchain]\npath = \"/tmp/evil\"\n",
        )
        .unwrap();
        for (rel, text) in [
            ("rust-toolchain", "stable\n"),
            (
                "crates/dn-sync/rust-toolchain.toml",
                "[toolchain]\nchannel = \"stable\"\n",
            ),
            (
                "crates/dn-sync/.cargo/config.toml",
                "[target.x86_64-unknown-linux-gnu]\nrunner = \"true\"\n",
            ),
        ] {
            std::fs::write(root.join(rel), text).unwrap();
            git(&root, &["add", rel]);
        }
        let (problems, _, _) = check(&root);
        for rel in [
            "rust-toolchain.toml: must be exactly",
            "rust-toolchain: only",
            "crates/dn-sync/rust-toolchain.toml: only",
            "crates/dn-sync/.cargo/config.toml: `target`",
        ] {
            assert!(
                problems.iter().any(|p| p.starts_with(rel)),
                "{rel}: {problems:?}"
            );
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn names_in_another_letter_case_are_read_and_refused() {
        let root = std::env::temp_dir().join(format!("xtask-unsafe-case-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("crates/dn-mobile/src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = []\n[workspace.lints.rust]\nunsafe_code = \"forbid\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("crates/dn-mobile/src/evil.RS"),
            "#[allow(unsafe_code)] pub fn f(p: *const u8) -> u8 { unsafe { p.read() } }",
        )
        .unwrap();
        git(&root, &["init", "-q"]);
        git(
            &root,
            &["add", "-f", "Cargo.toml", "crates/dn-mobile/src/evil.RS"],
        );
        let (problems, _, _) = check(&root);
        assert!(
            problems.iter().any(|p| p.contains("evil.RS: spelled")),
            "{problems:?}"
        );
        assert!(
            problems
                .iter()
                .any(|p| p.contains("evil.RS") && p.contains("unsafe")),
            "{problems:?}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
