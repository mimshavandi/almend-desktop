//! Removing one model from the Hugging Face cache, only when the person asks for it and
//! confirms (ADR-0027, amended). [`plan`] checks everything first and changes nothing;
//! [`Removal::execute`] then deletes exactly what the plan lists.
//!
//! What goes: the model's own files in its snapshot (a link, or a plain copy where links
//! aren't used) and, when nothing else in the cache points at them, the blob they lead to
//! (and the repo's link to the cache's shared store). A blob another revision or another
//! repo uses stays. Nothing outside the cache folder is ever touched, and the plan is
//! refused (nothing deleted) on anything that isn't the layout `huggingface_hub` makes:
//! a link that leaves the cache or its blob folders, a snapshot or repo folder that is
//! itself a link, a path with `..`, or a cache too large or too odd to check for sharing.

use crate::cache::{CachedModel, first_hop_in, in_shared_store, shared_store};
use crate::hub::validate_repo_id;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// More than this many entries under the cache's snapshots: the sharing check isn't done, so
/// nothing is deleted.
const MAX_SCANNED: usize = 500_000;
const MAX_DEPTH: usize = 10;

/// Why nothing was deleted, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Refused(pub String);

fn refuse<T>(why: impl Into<String>) -> Result<T, Refused> {
    Err(Refused(why.into()))
}

/// What a removal will delete. Built by [`plan`]; nothing has changed on disk yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    /// The repo's folder in the cache (`models--owner--name`), for the dialog.
    pub folder: PathBuf,
    /// Bytes that will be freed: blobs no other file in the cache uses.
    pub freed: u64,
    /// Blobs kept because another revision or repo uses them.
    pub shared_kept: usize,
    /// The model's files (paths in the repository), for the dialog.
    pub files: Vec<String>,
    snapshot: PathBuf,
    /// The model's own entries in its snapshot.
    links: Vec<PathBuf>,
    /// The repo's links into the shared store (removed after the snapshot entries).
    hops: Vec<PathBuf>,
    /// Blob files to delete, with their sizes.
    blobs: Vec<(PathBuf, u64)>,
}

/// What a removal did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub freed: u64,
    pub removed: usize,
}

/// A removal that stopped part-way: what was already deleted and what failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{path}: {message}")]
pub struct Failed {
    pub done: Report,
    pub path: String,
    pub message: String,
}

fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir())
}

fn segments(rel: &str) -> Result<Vec<&str>, Refused> {
    let segs: Vec<&str> = rel.split('/').collect();
    let plain = |s: &&str| {
        !s.is_empty() && *s != "." && *s != ".." && !s.contains(['\\', '\0', ':']) && s.len() < 256
    };
    if segs.is_empty() || !segs.iter().all(plain) {
        return refuse(format!(
            "The file name `{rel}` isn't one this cache can hold."
        ));
    }
    Ok(segs)
}

/// Checks what removing `m` from the cache at `cache_dir` would delete. Changes nothing.
pub fn plan(cache_dir: &Path, m: &CachedModel) -> Result<Removal, Refused> {
    let root = std::fs::canonicalize(cache_dir)
        .map_err(|e| Refused(format!("The cache folder can't be read: {e}.")))?;
    if validate_repo_id(&m.repo).is_err() {
        return refuse("The model's repository name isn't valid.");
    }
    let is_commit = m.revision.len() == 40 && m.revision.chars().all(|c| c.is_ascii_hexdigit());
    if !is_commit {
        return refuse("The model's revision isn't a commit.");
    }
    let folder = root.join(format!("models--{}", m.repo.replace('/', "--")));
    let snapshots = folder.join("snapshots");
    let snapshot = snapshots.join(&m.revision);
    if !real_dir(&folder) || !real_dir(&snapshots) || !real_dir(&snapshot) {
        return refuse("The model's folder in the cache isn't where it was found.");
    }
    let repo_blobs = std::fs::canonicalize(folder.join("blobs"))
        .ok()
        .filter(|b| b.starts_with(&root));
    let store = shared_store(cache_dir);

    let mut links = vec![];
    let mut hops: Vec<PathBuf> = vec![];
    let mut targets: Vec<PathBuf> = vec![];
    let mut sizes = std::collections::HashMap::new();
    for f in &m.variant.files {
        let segs = segments(&f.path)?;
        let mut p = snapshot.clone();
        for (i, s) in segs.iter().enumerate() {
            p.push(s);
            if i + 1 < segs.len() && !real_dir(&p) {
                return refuse(format!(
                    "`{}` has a folder that is a link or missing.",
                    f.path
                ));
            }
        }
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            return refuse(format!("`{}` has changed since it was found.", f.path));
        };
        if meta.is_dir() {
            return refuse(format!("`{}` is a folder, not a model file.", f.path));
        }
        if meta.file_type().is_symlink() {
            let Ok(target) = std::fs::canonicalize(&p) else {
                return refuse(format!("`{}` points at a file that is gone.", f.path));
            };
            let in_repo = repo_blobs
                .as_deref()
                .is_some_and(|b| target.parent() == Some(b));
            let in_store = store
                .as_deref()
                .is_some_and(|s| in_shared_store(&target, s));
            let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
            if !target.starts_with(&root) || !(in_repo || in_store) || !target.is_file() {
                return refuse(format!(
                    "`{}` points outside the cache's blob folders.",
                    f.path
                ));
            }
            if let Some(name) = first_hop_in(&p, repo_blobs.as_deref()) {
                let hop = folder.join("blobs").join(name);
                if hop != target && !hops.contains(&hop) {
                    hops.push(hop);
                }
            }
            sizes.insert(target.clone(), size);
            if !targets.contains(&target) {
                targets.push(target);
            }
        }
        links.push(p);
    }
    if links.is_empty() {
        return refuse("The model has no files to delete.");
    }

    // Who else in the cache uses these blobs?
    let ours: HashSet<&PathBuf> = links.iter().collect();
    let mut shared: HashSet<PathBuf> = HashSet::new();
    let mut shared_hops: HashSet<PathBuf> = HashSet::new();
    let mut seen = 0usize;
    let Ok(repos) = std::fs::read_dir(&root) else {
        return refuse("The cache folder can't be listed.");
    };
    for r in repos.flatten() {
        let snaps = r.path().join("snapshots");
        if !r.file_name().to_string_lossy().starts_with("models--") || !real_dir(&snaps) {
            continue;
        }
        let mut stack = vec![(snaps, 0usize)];
        while let Some((d, depth)) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                return refuse("A folder of the cache can't be read, so sharing can't be checked.");
            };
            for e in entries.flatten() {
                seen += 1;
                if seen > MAX_SCANNED || depth > MAX_DEPTH {
                    return refuse("The cache is too large to check for shared files.");
                }
                let p = e.path();
                let Ok(lm) = std::fs::symlink_metadata(&p) else {
                    continue;
                };
                if lm.is_dir() {
                    stack.push((p, depth + 1));
                } else if lm.file_type().is_symlink()
                    && !ours.contains(&p)
                    && let Ok(t) = std::fs::canonicalize(&p)
                    && targets.contains(&t)
                {
                    shared.insert(t);
                    let repo_blobs = p
                        .ancestors()
                        .find(|a| a.parent().is_some_and(|x| x.ends_with("snapshots")))
                        .and_then(|a| a.parent()?.parent().map(|r| r.join("blobs")))
                        .and_then(|b| std::fs::canonicalize(b).ok());
                    if let Some(rb) = repo_blobs
                        && let Some(name) = first_hop_in(&p, Some(&rb))
                    {
                        shared_hops.insert(rb.join(name));
                    }
                }
            }
        }
    }
    let hops: Vec<PathBuf> = hops
        .into_iter()
        .filter(|h| {
            let canon = std::fs::canonicalize(h.parent().unwrap_or(h))
                .map(|d| d.join(h.file_name().unwrap_or_default()))
                .unwrap_or_else(|_| h.clone());
            !shared_hops.contains(&canon)
        })
        .collect();
    let mut blobs = vec![];
    let mut freed = 0;
    for t in &targets {
        if !shared.contains(t) {
            let size = sizes.get(t).copied().unwrap_or(0);
            freed += size;
            blobs.push((t.clone(), size));
        }
    }
    // A plain copy (no link) is the model's own file.
    for p in &links {
        if std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file()) {
            let size = std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            freed += size;
        }
    }
    Ok(Removal {
        folder,
        freed,
        shared_kept: shared.len(),
        files: m.variant.files.iter().map(|f| f.path.clone()).collect(),
        snapshot,
        links,
        hops,
        blobs,
    })
}

impl Removal {
    /// Deletes what [`plan`] listed. Stops at the first thing it can't delete and says what was
    /// already gone; a file that is already gone is not an error.
    pub fn execute(&self) -> Result<Report, Failed> {
        let mut done = Report::default();
        let fail = |done: &Report, p: &Path, e: std::io::Error| Failed {
            done: done.clone(),
            path: p.display().to_string(),
            message: e.to_string(),
        };
        for p in self.links.iter().chain(self.hops.iter()) {
            // remove_file on a link removes the link, never what it points at.
            match std::fs::symlink_metadata(p) {
                Ok(m) if m.is_dir() => {
                    return Err(fail(
                        &done,
                        p,
                        std::io::Error::other("it is a folder now; nothing more was deleted"),
                    ));
                }
                Ok(m) => {
                    let plain = m.is_file();
                    let size = m.len();
                    std::fs::remove_file(p).map_err(|e| fail(&done, p, e))?;
                    done.removed += 1;
                    if plain {
                        done.freed += size;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(fail(&done, p, e)),
            }
        }
        for (p, size) in &self.blobs {
            match std::fs::symlink_metadata(p) {
                Ok(m) if m.is_file() => {
                    std::fs::remove_file(p).map_err(|e| fail(&done, p, e))?;
                    done.removed += 1;
                    done.freed += size;
                }
                Ok(_) => {
                    return Err(fail(
                        &done,
                        p,
                        std::io::Error::other("it is not a plain file now; it was left alone"),
                    ));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(fail(&done, p, e)),
            }
        }
        // Folders left empty inside the snapshot go too, then the snapshot itself.
        for p in &self.links {
            let mut d = p.parent();
            while let Some(dir) = d {
                if dir == self.snapshot || !dir.starts_with(&self.snapshot) {
                    break;
                }
                if std::fs::remove_dir(dir).is_err() {
                    break;
                }
                d = dir.parent();
            }
        }
        let _ = std::fs::remove_dir(&self.snapshot);
        Ok(done)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::cache::discover;
    use std::os::unix::fs::symlink;

    const REV: &str = "7c41481f57cb95916b40956ab2f0b139b296d974";
    const REV2: &str = "8d52592f68dc06a27c51067c3c0b240a407e0850";

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dn-cache-rm-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// One repo with `files` (relative name, blob hash, size) in the snapshot `rev`.
    fn repo(root: &Path, dir: &str, rev: &str, files: &[(&str, &str, usize)]) -> PathBuf {
        let repo = root.join(dir);
        let blobs = repo.join("blobs");
        let snap = repo.join("snapshots").join(rev);
        std::fs::create_dir_all(&blobs).unwrap();
        std::fs::create_dir_all(&snap).unwrap();
        for (rel, h, size) in files {
            let blob = blobs.join(h);
            if !blob.exists() {
                std::fs::write(&blob, vec![7u8; *size]).unwrap();
            }
            let at = snap.join(rel);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            symlink(&blob, &at).unwrap();
        }
        repo
    }

    fn model(root: &Path, repo: &str, rev: &str) -> CachedModel {
        discover(root)
            .into_iter()
            .find(|m| m.repo == repo && m.revision == rev)
            .expect("the model is found")
    }

    fn h(c: char) -> String {
        c.to_string().repeat(64)
    }

    #[test]
    fn an_unshared_model_goes_with_its_blob_and_nothing_else_does() {
        let root = tmp("plain");
        let a = repo(&root, "models--org--a", REV, &[("a-Q4.gguf", &h('a'), 100)]);
        let b = repo(&root, "models--org--b", REV, &[("b-Q4.gguf", &h('b'), 40)]);
        let m = model(&root, "org/a", REV);
        let p = plan(&root, &m).unwrap();
        assert_eq!((p.freed, p.shared_kept), (100, 0));
        assert_eq!(p.folder, std::fs::canonicalize(&a).unwrap());
        let r = p.execute().unwrap();
        assert_eq!(r.freed, 100);
        assert!(!a.join("blobs").join(h('a')).exists());
        assert!(
            std::fs::symlink_metadata(a.join("snapshots").join(REV).join("a-Q4.gguf")).is_err()
        );
        assert!(
            !a.join("snapshots").join(REV).exists(),
            "the empty snapshot goes"
        );
        assert!(
            b.join("blobs").join(h('b')).exists(),
            "another repo is untouched"
        );
        assert!(discover(&root).iter().all(|m| m.repo != "org/a"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_blob_another_revision_uses_stays() {
        let root = tmp("rev");
        let a = repo(&root, "models--org--a", REV, &[("a-Q4.gguf", &h('a'), 100)]);
        repo(
            &root,
            "models--org--a",
            REV2,
            &[("a-Q4.gguf", &h('a'), 100)],
        );
        let p = plan(&root, &model(&root, "org/a", REV)).unwrap();
        assert_eq!((p.freed, p.shared_kept), (0, 1));
        let r = p.execute().unwrap();
        assert_eq!(r.freed, 0);
        assert!(
            a.join("blobs").join(h('a')).exists(),
            "the other revision still has its file"
        );
        assert!(model(&root, "org/a", REV2).variant.total_size == 100);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_blob_another_repo_links_to_stays() {
        let root = tmp("cross");
        let a = repo(&root, "models--org--a", REV, &[("a.gguf", &h('a'), 100)]);
        // Another repo whose snapshot link goes straight into the first repo's blob.
        let other = root.join("models--org--b");
        std::fs::create_dir_all(other.join("blobs")).unwrap();
        let snap = other.join("snapshots").join(REV);
        std::fs::create_dir_all(&snap).unwrap();
        symlink(a.join("blobs").join(h('a')), snap.join("b.gguf")).unwrap();
        let p = plan(&root, &model(&root, "org/a", REV)).unwrap();
        assert_eq!(p.shared_kept, 1);
        p.execute().unwrap();
        assert!(a.join("blobs").join(h('a')).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_split_model_loses_every_part() {
        let root = tmp("split");
        let a = repo(
            &root,
            "models--org--a",
            REV,
            &[
                ("Q8/a-00001-of-00002.gguf", &h('1'), 50),
                ("Q8/a-00002-of-00002.gguf", &h('2'), 60),
                ("a-Q4.gguf", &h('3'), 30),
            ],
        );
        let m = discover(&root)
            .into_iter()
            .find(|m| m.variant.files.len() == 2)
            .unwrap();
        let p = plan(&root, &m).unwrap();
        assert_eq!(p.freed, 110);
        p.execute().unwrap();
        assert!(!a.join("blobs").join(h('1')).exists() && !a.join("blobs").join(h('2')).exists());
        assert!(
            a.join("blobs").join(h('3')).exists(),
            "the other variant stays"
        );
        assert!(
            !a.join("snapshots").join(REV).join("Q8").exists(),
            "its emptied folder goes"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_shared_store_layout_is_cleaned_and_a_shared_store_blob_stays() {
        let root = tmp("store");
        // <cache>/blobs/<xx>/<hash> is the store; the repo's blobs/<sha> links to it.
        let store = root.join("blobs");
        std::fs::create_dir_all(store.join("ab")).unwrap();
        std::fs::write(store.join(".huggingface-shared-blobs"), b"").unwrap();
        let xet = "ab".to_string() + &"c".repeat(62);
        std::fs::write(store.join("ab").join(&xet), vec![1u8; 70]).unwrap();
        for (dir, rev) in [("models--org--a", REV), ("models--org--b", REV)] {
            let repo = root.join(dir);
            std::fs::create_dir_all(repo.join("blobs")).unwrap();
            symlink(store.join("ab").join(&xet), repo.join("blobs").join(h('d'))).unwrap();
            let snap = repo.join("snapshots").join(rev);
            std::fs::create_dir_all(&snap).unwrap();
            symlink(repo.join("blobs").join(h('d')), snap.join("m.gguf")).unwrap();
        }
        // Both repos share the blob: the first removal keeps it.
        let p = plan(&root, &model(&root, "org/a", REV)).unwrap();
        assert_eq!((p.freed, p.shared_kept), (0, 1));
        p.execute().unwrap();
        assert!(store.join("ab").join(&xet).exists());
        assert!(
            std::fs::symlink_metadata(root.join("models--org--a/blobs").join(h('d'))).is_err(),
            "its own link into the store goes"
        );
        // The second one was the last user: the store file goes.
        let p = plan(&root, &model(&root, "org/b", REV)).unwrap();
        assert_eq!(p.freed, 70);
        p.execute().unwrap();
        assert!(!store.join("ab").join(&xet).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_link_that_leaves_the_cache_is_refused_and_the_file_outside_is_untouched() {
        let root = tmp("escape");
        let outside = tmp("escape-outside").join("secret.gguf");
        std::fs::write(&outside, b"secret").unwrap();
        let a = repo(&root, "models--org--a", REV, &[("ok.gguf", &h('a'), 10)]);
        let m = model(&root, "org/a", REV);
        // After the scan, the snapshot's link is swapped for one that leaves the cache.
        let at = a.join("snapshots").join(REV).join("ok.gguf");
        std::fs::remove_file(&at).unwrap();
        symlink(&outside, &at).unwrap();
        let e = plan(&root, &m).unwrap_err();
        assert!(e.0.contains("outside the cache"), "{e}");
        assert_eq!(std::fs::read(&outside).unwrap(), b"secret");
        assert!(std::fs::symlink_metadata(&at).is_ok(), "nothing deleted");
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(outside.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_snapshot_or_repo_folder_that_is_a_link_is_refused() {
        let root = tmp("dirlink");
        let real = tmp("dirlink-real");
        let a = repo(&real, "models--org--a", REV, &[("a.gguf", &h('a'), 10)]);
        // The cache's repo folder is a link to a folder elsewhere.
        symlink(&a, root.join("models--org--a")).unwrap();
        let m = CachedModel {
            repo: "org/a".into(),
            revision: REV.into(),
            refs: vec![],
            variant: discover(&real)[0].variant.clone(),
            path: PathBuf::new(),
        };
        let e = plan(&root, &m).unwrap_err();
        assert!(e.0.contains("isn't where it was found"), "{e}");
        assert!(a.join("blobs").join(h('a')).exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&real).unwrap();
    }

    #[test]
    fn names_that_climb_out_of_the_snapshot_are_refused() {
        let root = tmp("dots");
        repo(&root, "models--org--a", REV, &[("a.gguf", &h('a'), 10)]);
        let base = model(&root, "org/a", REV);
        for bad in [
            "../a.gguf",
            "x/../../a.gguf",
            "/etc/a.gguf",
            "a//b.gguf",
            "a\\b.gguf",
            "",
        ] {
            let mut m = base.clone();
            m.variant.files[0].path = bad.into();
            assert!(plan(&root, &m).is_err(), "{bad:?} must be refused");
        }
        for bad in ["../x", "org/../a", "a", ""] {
            let mut m = base.clone();
            m.repo = bad.into();
            assert!(plan(&root, &m).is_err(), "repo {bad:?} must be refused");
        }
        let mut m = base.clone();
        m.revision = "../../etc".into();
        assert!(plan(&root, &m).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_failure_says_what_was_deleted_and_what_failed() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp("fail");
        let a = repo(&root, "models--org--a", REV, &[("a.gguf", &h('a'), 10)]);
        let p = plan(&root, &model(&root, "org/a", REV)).unwrap();
        // The blob folder can't be written to: the link goes, the blob doesn't.
        let blobs = a.join("blobs");
        std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(0o555)).unwrap();
        let denied = std::fs::write(blobs.join("probe"), b"x").is_err();
        let out = p.execute();
        std::fs::set_permissions(&blobs, std::fs::Permissions::from_mode(0o755)).unwrap();
        if denied {
            let e = out.unwrap_err();
            assert_eq!(e.done.removed, 1, "the snapshot link was already deleted");
            assert!(e.path.ends_with(&h('a')), "{}", e.path);
            assert!(blobs.join(h('a')).exists());
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_model_whose_files_changed_since_the_scan_is_refused() {
        let root = tmp("changed");
        let a = repo(&root, "models--org--a", REV, &[("a.gguf", &h('a'), 10)]);
        let m = model(&root, "org/a", REV);
        std::fs::remove_file(a.join("snapshots").join(REV).join("a.gguf")).unwrap();
        assert!(plan(&root, &m).unwrap_err().0.contains("changed"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
