//! Models already on disk (ADR-0011): GGUFs in the standard Hugging Face cache, and the ones
//! Almend downloaded itself.
//!
//! **Read-only.** This module only lists directories, reads metadata, symlink targets and
//! `refs/*` files. It has no delete or write API: the Hugging Face cache belongs to other
//! tools. The one way Almend deletes in it is [`crate::cache_remove`], on the person's own
//! confirmed request for one model (ADR-0027). Files Almend downloaded itself carry a
//! [`SourceManifest`]; see [`list_downloaded`].
//!
//! Cache layout (huggingface_hub): `<cache>/models--<owner>--<name>/snapshots/<commit>/<path>`,
//! each file normally a symlink to `../../blobs/<hash>`, where `<hash>` is the file's SHA-256
//! for LFS files. Where symlinks aren't available (some Windows setups) the snapshot holds
//! plain copies and the hash is unknown.
//!
//! Current `huggingface_hub` releases also keep a store shared by all repos of the cache
//! (#950): the file is `<cache>/blobs/<xx>/<hash>` (named by its Xet hash, in a folder of its
//! first two characters), marked by `<cache>/blobs/.huggingface-shared-blobs`, and the repo's
//! `blobs/<sha256>` is a link to it. Snapshot links may end there as well.

use crate::hub::{GgufVariant, RepoFile, SourceManifest, gguf_variants, validate_repo_id};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The Hugging Face hub cache: `$HF_HUB_CACHE`, else `$HF_HOME/hub`, else
/// `$XDG_CACHE_HOME/huggingface/hub`, else `~/.cache/huggingface/hub` (also on macOS and
/// Windows, like huggingface_hub; on Windows the home is `%USERPROFILE%` first).
pub fn hf_cache_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(p) = env("HF_HUB_CACHE") {
        return Some(p);
    }
    if let Some(p) = env("HF_HOME") {
        return Some(p.join("hub"));
    }
    if let Some(p) = env("XDG_CACHE_HOME") {
        return Some(p.join("huggingface").join("hub"));
    }
    let home = if cfg!(windows) {
        env("USERPROFILE").or_else(|| env("HOME"))
    } else {
        env("HOME").or_else(|| env("USERPROFILE"))
    };
    home.map(|h| h.join(".cache").join("huggingface").join("hub"))
}

/// One GGUF variant found in the Hugging Face cache.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CachedModel {
    pub repo: String,
    /// Snapshot directory name (the commit SHA).
    pub revision: String,
    /// Branches/tags in `refs/` that point at this snapshot (e.g. `main`).
    pub refs: Vec<String>,
    /// File sizes from disk; `sha256` from the blob name when it is a 64-hex LFS hash
    /// (not re-hashed here: hash before trusting it for anything but display).
    pub variant: GgufVariant,
    /// Path to load (first part), inside the snapshot.
    pub path: PathBuf,
}

/// A model Almend downloaded from the Hub (has a source manifest).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DownloadedModel {
    pub path: PathBuf,
    pub manifest: SourceManifest,
}

const MAX_REPOS: usize = 10_000;
const MAX_FILES_PER_SNAPSHOT: usize = 10_000;

/// Every complete GGUF variant in `cache_dir`, sorted by repo then name. Missing or
/// unreadable directories are skipped, never an error.
pub fn discover(cache_dir: &Path) -> Vec<CachedModel> {
    let mut out = vec![];
    let Ok(entries) = std::fs::read_dir(cache_dir) else {
        return out;
    };
    let shared = shared_store(cache_dir);
    for e in entries.flatten().take(MAX_REPOS) {
        // A name that isn't UTF-8 can't be named the same way by the model check: skipped.
        let Ok(name) = e.file_name().into_string() else {
            continue;
        };
        let Some(rest) = name.strip_prefix("models--") else {
            continue;
        };
        // `models--owner--name`; names may contain `-` but not `--`.
        let Some((owner, model)) = rest.split_once("--") else {
            continue;
        };
        let repo = format!("{owner}/{model}");
        if validate_repo_id(&repo).is_err() {
            continue;
        }
        // Never follow a symlinked repo or snapshot directory out of the cache.
        if !e.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let dir = e.path();
        let refs = read_refs(&dir.join("refs"));
        // Snapshot links may only point into this repo's own blob store, or the cache's
        // shared one. A repo with neither has nothing a link could be checked against.
        let blobs = BlobStores {
            repo: std::fs::canonicalize(dir.join("blobs")).ok(),
            shared: shared.clone(),
        };
        if blobs.repo.is_none() && blobs.shared.is_none() {
            continue;
        }
        let Ok(snaps) = std::fs::read_dir(dir.join("snapshots")) else {
            continue;
        };
        for s in snaps.flatten() {
            let Ok(revision) = s.file_name().into_string() else {
                continue;
            };
            let is_commit = revision.len() == 40 && revision.chars().all(|c| c.is_ascii_hexdigit());
            if !is_commit || !s.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let snap = s.path();
            let files = snapshot_files(&snap, &blobs);
            for variant in gguf_variants(&files) {
                let Some(first) = variant.files.first() else {
                    continue;
                };
                let path = join_repo_path(&snap, &first.path);
                out.push(CachedModel {
                    repo: repo.clone(),
                    revision: revision.clone(),
                    refs: refs
                        .iter()
                        .filter(|(_, sha)| *sha == revision)
                        .map(|(r, _)| r.clone())
                        .collect(),
                    variant,
                    path,
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.repo, &a.variant.name).cmp(&(&b.repo, &b.variant.name)));
    out
}

/// [`discover`] on [`hf_cache_dir`].
pub fn discover_default() -> Vec<CachedModel> {
    hf_cache_dir().map(|d| discover(&d)).unwrap_or_default()
}

/// Models Almend downloaded into `models_dir/hf/…`: each has `<first part>.source.json`, and
/// only complete, verified downloads are returned (every part present with its size and a
/// `.sha256` marker matching the manifest, i.e. it passed the hash check when downloaded).
pub fn list_downloaded(models_dir: &Path) -> Vec<DownloadedModel> {
    let mut out = vec![];
    let mut stack = vec![(models_dir.join("hf"), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > 8 {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push((p, depth + 1));
            } else if let Some(model) = p
                .to_str()
                .and_then(|s| s.strip_suffix(".source.json"))
                .map(PathBuf::from)
                && let Some(manifest) = SourceManifest::read(&model)
                && model.is_file()
                && verified(models_dir, &manifest)
            {
                out.push(DownloadedModel {
                    path: model,
                    manifest,
                });
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn verified(models_dir: &Path, m: &SourceManifest) -> bool {
    !m.files.is_empty()
        && m.files.iter().all(|f| {
            let Some(sha) = f.sha256.as_deref() else {
                return false;
            };
            crate::hub::HubClient::local_path(models_dir, &m.repo, &f.path)
                .is_ok_and(|p| crate::download::is_verified_blocking(&p, f.size, sha))
        })
}

/// `refs/<name>` files: (ref name, commit). Nested refs (`refs/pr/1`) included.
fn read_refs(dir: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((d, prefix)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            let name = format!("{prefix}{}", e.file_name().to_string_lossy());
            match e.file_type() {
                Ok(t) if t.is_dir() && prefix.matches('/').count() < 4 => {
                    stack.push((e.path(), format!("{name}/")))
                }
                Ok(t) if t.is_file() => {
                    if let Ok(sha) = std::fs::read_to_string(e.path()) {
                        out.push((name, sha.trim().to_string()));
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The places a snapshot link may end, canonical.
struct BlobStores {
    /// The repo's own `blobs`.
    repo: Option<PathBuf>,
    /// The cache's shared store, `<cache>/blobs`, when the cache marks it as one.
    shared: Option<PathBuf>,
}

/// `<cache>/blobs` if `huggingface_hub` made it as the shared store: it holds the marker
/// file, and it is really inside the cache (not a link out of it).
pub(crate) fn shared_store(cache_dir: &Path) -> Option<PathBuf> {
    let cache = std::fs::canonicalize(cache_dir).ok()?;
    let store = std::fs::canonicalize(cache_dir.join("blobs")).ok()?;
    if store.parent() != Some(cache.as_path()) {
        return None;
    }
    let marker = std::fs::symlink_metadata(store.join(".huggingface-shared-blobs")).ok()?;
    marker.is_file().then_some(store)
}

/// Whether the canonical path `target` is `<store>/<xx>/<hash>`: a file of the shared store.
pub(crate) fn in_shared_store(target: &Path, store: &Path) -> bool {
    target.parent().is_some_and(|d| {
        d.parent() == Some(store)
            && d.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() == 2 && n.chars().all(|c| c.is_ascii_hexdigit()))
    })
}

/// GGUF files under a snapshot, as repo-relative paths. Dangling links (download still
/// running or blob removed) and links that end anywhere but in the repo's own blob directory
/// or the cache's shared store (`<store>/<xx>/<hash>`) are skipped.
fn snapshot_files(snap: &Path, blobs: &BlobStores) -> Vec<RepoFile> {
    let mut out = vec![];
    let mut stack = vec![(snap.to_path_buf(), String::new(), 0usize)];
    while let Some((d, prefix, depth)) = stack.pop() {
        if depth > 8 || out.len() >= MAX_FILES_PER_SNAPSHOT {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in entries.flatten() {
            // Skipped as the model check would refuse them: a name that isn't UTF-8, and a
            // `models--…` folder nested in a snapshot (it would look like another repo).
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            let rel = format!("{prefix}{name}");
            let p = e.path();
            // symlink_metadata: don't recurse through directory symlinks.
            let Ok(lm) = std::fs::symlink_metadata(&p) else {
                continue;
            };
            if lm.is_dir() {
                if !name.starts_with("models--") {
                    stack.push((p, format!("{rel}/"), depth + 1));
                }
                continue;
            }
            if !name.to_ascii_lowercase().ends_with(".gguf") {
                continue;
            }
            // Follows the link; fails for a dangling one.
            let Ok(m) = std::fs::metadata(&p) else {
                continue;
            };
            if !m.is_file() {
                continue;
            }
            let sha256 = if lm.file_type().is_symlink() {
                // Resolve the whole chain; it must end in this repo's blobs or the store.
                let Ok(target) = std::fs::canonicalize(&p) else {
                    continue;
                };
                let in_repo = blobs
                    .repo
                    .as_deref()
                    .is_some_and(|b| target.parent() == Some(b));
                let in_store = blobs
                    .shared
                    .as_deref()
                    .is_some_and(|s| in_shared_store(&target, s));
                if !in_repo && !in_store {
                    continue;
                }
                // In the repo's blobs the name is the file's SHA-256. In the store it is the
                // Xet hash, which isn't: the SHA-256 is the name of the repo blob the
                // snapshot links to first, if it does (else none is shown).
                let named = if in_repo {
                    target.file_name().map(PathBuf::from)
                } else {
                    first_hop_in(&p, blobs.repo.as_deref())
                };
                named
                    .map(|n| n.to_string_lossy().to_ascii_lowercase())
                    .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
            } else {
                None
            };
            out.push(RepoFile {
                path: rel,
                size: m.len(),
                sha256,
            });
        }
    }
    out
}

/// The file name `link` points at, when that is a file of `repo_blobs` (the first hop of a
/// chain of links).
pub(crate) fn first_hop_in(link: &Path, repo_blobs: Option<&Path>) -> Option<PathBuf> {
    let hop = link.parent()?.join(std::fs::read_link(link).ok()?);
    let dir = std::fs::canonicalize(hop.parent()?).ok()?;
    (Some(dir.as_path()) == repo_blobs).then(|| hop.file_name().map(PathBuf::from))?
}

fn join_repo_path(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for seg in rel.split('/') {
        p.push(seg);
    }
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dn-cache-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    const REV: &str = "7c41481f57cb95916b40956ab2f0b139b296d974";

    #[cfg(unix)]
    fn link(target: &Path, at: &Path) {
        std::os::unix::fs::symlink(target, at).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn discover_skips_nested_repos_and_names_that_arent_utf8() {
        use std::os::unix::ffi::OsStrExt;
        let root = tmp("nested");
        let repo = root.join("models--org--m");
        let blobs = repo.join("blobs");
        let snap = repo.join("snapshots").join(REV);
        std::fs::create_dir_all(&blobs).unwrap();
        let h = "e".repeat(64);
        std::fs::write(blobs.join(&h), vec![0u8; 10]).unwrap();
        let nested = snap.join("models--evil--x").join("snapshots").join(REV);
        std::fs::create_dir_all(&nested).unwrap();
        link(&blobs.join(&h), &nested.join("e.gguf"));
        // Some filesystems (APFS) refuse such a name outright; then there's nothing to skip.
        let odd = snap.join(std::ffi::OsStr::from_bytes(b"m\xff.gguf"));
        let _ = std::os::unix::fs::symlink(blobs.join(&h), &odd);
        link(&blobs.join(&h), &snap.join("ok.gguf"));
        let found: Vec<String> = discover(&root)
            .into_iter()
            .map(|m| m.variant.files[0].path.clone())
            .collect();
        assert_eq!(found, ["ok.gguf"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Lay out a cache like huggingface_hub does (symlinks on Unix, copies elsewhere).
    fn fake_cache(root: &Path) -> (String, PathBuf) {
        let repo = root.join("models--Qwen--Qwen3-8B-GGUF");
        let blobs = repo.join("blobs");
        let snap = repo.join("snapshots").join(REV);
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(snap.join("Q8_0")).unwrap();
        std::fs::create_dir_all(repo.join("refs")).unwrap();
        std::fs::write(repo.join("refs/main"), REV).unwrap();
        let hash = "d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785".to_string();
        let files = [
            (hash.clone(), "Qwen3-8B-Q4_K_M.gguf", 100usize),
            ("a".repeat(64), "Q8_0/Qwen3-8B-Q8_0-00001-of-00002.gguf", 50),
            ("b".repeat(64), "Q8_0/Qwen3-8B-Q8_0-00002-of-00002.gguf", 60),
            ("c".repeat(64), "README.md", 3),
        ];
        for (h, rel, size) in files {
            let blob = blobs.join(&h);
            std::fs::write(&blob, vec![0u8; size]).unwrap();
            let at = snap.join(rel);
            #[cfg(unix)]
            link(&blob, &at);
            #[cfg(not(unix))]
            std::fs::copy(&blob, &at).unwrap();
        }
        // A download still running: link to a missing blob.
        #[cfg(unix)]
        link(
            &blobs.join("f".repeat(64)),
            &snap.join("Qwen3-8B-Q6_K.gguf"),
        );
        // Not a model repo.
        std::fs::create_dir_all(root.join("datasets--x--y/snapshots/1")).unwrap();
        // Hostile layouts, all ignored:
        #[cfg(unix)]
        {
            // a link escaping the blob store,
            let outside = root.join("secret.gguf");
            std::fs::write(&outside, b"x").unwrap();
            link(&outside, &snap.join("escape.gguf"));
            // a snapshot that isn't a commit SHA,
            let odd = repo.join("snapshots/not-a-sha");
            std::fs::create_dir_all(&odd).unwrap();
            link(&blobs.join(&hash), &odd.join("Qwen3-8B-Q4_K_M.gguf"));
            // a symlinked snapshot directory pointing elsewhere,
            let elsewhere = root.join("elsewhere");
            std::fs::create_dir_all(&elsewhere).unwrap();
            std::fs::write(elsewhere.join("x-Q2_K.gguf"), b"x").unwrap();
            link(&elsewhere, &repo.join("snapshots").join("b".repeat(40)));
            // and a symlinked repo directory.
            link(&repo, &root.join("models--Evil--Mirror"));
        }
        (hash, snap)
    }

    #[test]
    fn finds_variants_in_hf_cache() {
        let root = tmp("hf");
        let (hash, snap) = fake_cache(&root);
        let before: Vec<_> = walk(&root);
        let found = discover(&root);
        let names: Vec<_> = found.iter().map(|m| m.variant.name.as_str()).collect();
        assert_eq!(names, ["Qwen3-8B-Q4_K_M", "Qwen3-8B-Q8_0"]);
        let q4 = &found[0];
        assert_eq!(q4.repo, "Qwen/Qwen3-8B-GGUF");
        assert_eq!(q4.revision, REV);
        assert_eq!(q4.refs, ["main"]);
        assert_eq!(q4.path, snap.join("Qwen3-8B-Q4_K_M.gguf"));
        assert_eq!(q4.variant.total_size, 100);
        #[cfg(unix)]
        assert_eq!(q4.variant.files[0].sha256.as_deref(), Some(hash.as_str()));
        #[cfg(not(unix))]
        let _ = hash;
        let q8 = &found[1];
        assert_eq!(q8.variant.files.len(), 2);
        assert_eq!(q8.variant.total_size, 110);
        assert_eq!(
            q8.path,
            snap.join("Q8_0").join("Qwen3-8B-Q8_0-00001-of-00002.gguf")
        );
        // Read-only: nothing created, changed or removed.
        assert_eq!(walk(&root), before);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The layout the current `hf` writes (#950): the file is stored once at the top of the
    /// cache, `blobs/<xx>/<xet hash>`, the repo's `blobs/<sha256>` links to it, and the
    /// snapshot links to the repo's blob.
    #[cfg(unix)]
    fn shared_cache(root: &Path) -> (String, PathBuf) {
        let repo = root.join("models--ggml-org--test-model");
        let snap = repo.join("snapshots").join(REV);
        std::fs::create_dir_all(&snap).unwrap();
        std::fs::create_dir_all(repo.join("blobs")).unwrap();
        std::fs::create_dir_all(repo.join("refs")).unwrap();
        std::fs::write(repo.join("refs/main"), REV).unwrap();
        std::fs::create_dir_all(root.join("blobs/7c")).unwrap();
        std::fs::write(root.join("blobs/.huggingface-shared-blobs"), "1\n").unwrap();
        let xet = format!("7c{}", "f".repeat(62));
        std::fs::write(root.join("blobs/7c").join(&xet), vec![0u8; 100]).unwrap();
        let sha = "2".repeat(64);
        link(
            Path::new(&format!("../../blobs/7c/{xet}")),
            &repo.join("blobs").join(&sha),
        );
        link(
            Path::new(&format!("../../blobs/{sha}")),
            &snap.join("m-Q4_K_M.gguf"),
        );
        (sha, snap)
    }

    #[test]
    #[cfg(unix)]
    fn finds_a_model_in_the_shared_blob_layout() {
        let root = tmp("shared");
        let (sha, snap) = shared_cache(&root);
        let before = walk(&root);
        let found = discover(&root);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].repo, "ggml-org/test-model");
        assert_eq!(found[0].refs, ["main"]);
        assert_eq!(found[0].path, snap.join("m-Q4_K_M.gguf"));
        assert_eq!(found[0].variant.total_size, 100);
        // The name shown is the repo blob's (the file's SHA-256), not the store's hash.
        assert_eq!(
            found[0].variant.files[0].sha256.as_deref(),
            Some(sha.as_str())
        );
        assert_eq!(walk(&root), before, "read-only");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn a_link_straight_into_the_store_has_no_sha256_to_show() {
        let root = tmp("shared-direct");
        let (_, snap) = shared_cache(&root);
        let xet = format!("7c{}", "f".repeat(62));
        link(
            &root.join("blobs/7c").join(&xet),
            &snap.join("direct-Q4_K_M.gguf"),
        );
        let found = discover(&root);
        let direct = found
            .iter()
            .find(|m| m.variant.name == "direct-Q4_K_M")
            .expect("listed");
        assert_eq!(direct.variant.files[0].sha256, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn the_shared_store_is_used_only_when_the_cache_marks_it() {
        let root = tmp("shared-nomark");
        shared_cache(&root);
        std::fs::remove_file(root.join("blobs/.huggingface-shared-blobs")).unwrap();
        assert!(discover(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn links_out_of_the_shared_store_are_still_refused() {
        let root = tmp("shared-escape");
        let (_, snap) = shared_cache(&root);
        // Two levels below a `blobs` folder, but not the cache's own.
        let other = root.join("elsewhere/blobs/7c");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("x"), b"x").unwrap();
        link(&other.join("x"), &snap.join("outside-Q4_K_M.gguf"));
        // A store file one level too deep or a plain file in `blobs/` itself.
        std::fs::create_dir_all(root.join("blobs/7c/deep")).unwrap();
        std::fs::write(root.join("blobs/7c/deep/y"), b"y").unwrap();
        link(
            &root.join("blobs/7c/deep/y"),
            &snap.join("deep-Q4_K_M.gguf"),
        );
        std::fs::write(root.join("blobs/top"), b"z").unwrap();
        link(&root.join("blobs/top"), &snap.join("top-Q4_K_M.gguf"));
        let names: Vec<_> = discover(&root)
            .into_iter()
            .map(|m| m.variant.name)
            .collect();
        assert_eq!(names, ["m-Q4_K_M"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn a_repo_cant_link_into_another_repos_blobs_through_the_shared_layout() {
        let root = tmp("shared-other-repo");
        let (_, snap) = shared_cache(&root);
        let other = root.join("models--evil--x/blobs");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("3".repeat(64)), b"x").unwrap();
        link(&other.join("3".repeat(64)), &snap.join("other-Q4_K_M.gguf"));
        let names: Vec<_> = discover(&root)
            .into_iter()
            .map(|m| m.variant.name)
            .collect();
        assert_eq!(names, ["m-Q4_K_M"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A cache whose `blobs` is a link to a folder outside it, with a real marker there, is
    /// not a shared store: nothing is listed through it, and the re-hash calls it outside.
    #[test]
    #[cfg(unix)]
    fn a_blobs_folder_that_links_out_of_the_cache_is_not_the_store() {
        let outer = tmp("shared-linked-out");
        let root = outer.join("cache");
        let far = outer.join("far");
        std::fs::create_dir_all(&root).unwrap();
        let (sha, snap) = shared_cache(&root);
        // Move the store out and leave a link to it where `blobs` was.
        std::fs::rename(root.join("blobs"), &far).unwrap();
        link(&far, &root.join("blobs"));
        assert!(far.join(".huggingface-shared-blobs").is_file());
        assert_eq!(shared_store(&root), None);
        assert!(discover(&root).is_empty());
        let r = crate::check::rehash_hf_blob(&snap.join("m-Q4_K_M.gguf"), &root, |_| {}).unwrap();
        assert!(matches!(r, crate::check::Rehash::Outside { .. }), "{r:?}");
        let _ = sha;
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    #[cfg(unix)]
    fn a_marker_that_is_a_link_does_not_make_a_shared_store() {
        let root = tmp("shared-marker-link");
        shared_cache(&root);
        let marker = root.join("blobs/.huggingface-shared-blobs");
        let real = root.join("marker-elsewhere");
        std::fs::rename(&marker, &real).unwrap();
        link(&real, &marker);
        assert_eq!(shared_store(&root), None);
        assert!(discover(&root).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(unix)]
    fn only_a_two_character_hex_folder_is_a_store_folder() {
        let root = tmp("shared-folder-names");
        let (_, snap) = shared_cache(&root);
        for (i, dir) in ["zz", "abc", "a"].into_iter().enumerate() {
            let d = root.join("blobs").join(dir);
            std::fs::create_dir_all(&d).unwrap();
            let f = d.join(format!("{i}{}", "a".repeat(62)));
            std::fs::write(&f, b"x").unwrap();
            link(&f, &snap.join(format!("odd{i}-Q4_K_M.gguf")));
        }
        let names: Vec<_> = discover(&root)
            .into_iter()
            .map(|m| m.variant.name)
            .collect();
        assert_eq!(names, ["m-Q4_K_M"]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn missing_cache_is_empty() {
        assert!(discover(Path::new("/nonexistent/dn-cache")).is_empty());
    }

    #[test]
    fn lists_only_files_with_manifests() {
        let dir = tmp("ours");
        let d = dir.join("hf/o--n");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("m.gguf"), b"x").unwrap();
        std::fs::write(d.join("m.gguf.sha256"), "a".repeat(64)).unwrap();
        std::fs::write(d.join("other.gguf"), b"x").unwrap();
        // Downloaded but its marker doesn't match: not listed.
        std::fs::write(d.join("bad.gguf"), b"x").unwrap();
        std::fs::write(d.join("bad.gguf.sha256"), "b".repeat(64)).unwrap();
        let m = SourceManifest {
            source: "huggingface".into(),
            endpoint: "https://huggingface.co".into(),
            repo: "o/n".into(),
            revision: REV.into(),
            files: vec![RepoFile {
                path: "m.gguf".into(),
                size: 1,
                sha256: Some("a".repeat(64)),
            }],
            license: crate::hub::LicenseInfo::classify(Some("mit"), None, None),
            card_url: "https://huggingface.co/o/n".into(),
            downloaded_at: 1,
            chat_template: None,
            claimed_upstream: None,
        };
        std::fs::write(
            SourceManifest::path_for(&d.join("m.gguf")),
            serde_json::to_vec(&m).unwrap(),
        )
        .unwrap();
        let mut bad = m.clone();
        bad.files[0].path = "bad.gguf".into();
        std::fs::write(
            SourceManifest::path_for(&d.join("bad.gguf")),
            serde_json::to_vec(&bad).unwrap(),
        )
        .unwrap();
        // A manifest whose model file is gone is ignored.
        std::fs::write(
            SourceManifest::path_for(&d.join("gone.gguf")),
            serde_json::to_vec(&m).unwrap(),
        )
        .unwrap();
        let l = list_downloaded(&dir);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].path, d.join("m.gguf"));
        assert_eq!(l[0].manifest.repo, "o/n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_dir_env_precedence() {
        // Pure function of the environment; only check the default shape here to avoid
        // mutating process env in parallel tests.
        if std::env::var_os("HF_HUB_CACHE").is_none()
            && std::env::var_os("HF_HOME").is_none()
            && std::env::var_os("XDG_CACHE_HOME").is_none()
        {
            let d = hf_cache_dir().unwrap();
            assert!(d.ends_with(Path::new(".cache/huggingface/hub")));
        }
    }

    /// (path, len, is_symlink) of everything under `root`.
    fn walk(root: &Path) -> Vec<(PathBuf, u64, bool)> {
        let mut out = vec![];
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let m = std::fs::symlink_metadata(e.path()).unwrap();
                if m.is_dir() {
                    stack.push(e.path());
                }
                out.push((e.path(), m.len(), m.file_type().is_symlink()));
            }
        }
        out.sort();
        out
    }
}
