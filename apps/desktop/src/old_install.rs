//! Bringing over what the earlier app id kept (`io.demios.app`), once, at the first start.
//!
//! The earlier preview kept its data in a folder named for its old id, its downloaded models
//! in `demios/models`, and its keys in the system keychain under the same old id. A start
//! where the new data folder doesn't exist yet copies them over:
//!
//! - The folders are copied beside their new place, checked (the same files, the same sizes,
//!   the same bytes for what was copied), and only then renamed into place. Models are linked
//!   rather than copied when the file system allows it, so a download of several gigabytes
//!   isn't written twice.
//! - Keys are copied one by one, read back, and never written over a key that is already there.
//! - **Nothing of the old install is changed or deleted.** The old app, if it is still
//!   installed, keeps working, and the person removes the old data when they choose.
//! - A copy that can't be checked fails the start with the reason. It never falls back to an
//!   empty folder, since that would look like lost data.
//!
//! What was done is written to `old-install.json` in the new folder, and the window says it
//! once ([`crate::start::Notice::BroughtOver`]). A folder that has that file is never
//! brought over again.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use dn_secrets::{SecretId, SecretStore};
use serde::{Deserialize, Serialize};

/// The id the earlier app used for its data folder and its keychain service.
pub const OLD_APP_ID: &str = "io.demios.app";
/// What this start did, kept in the new data folder.
pub const REPORT_FILE: &str = "old-install.json";

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct MoveError(pub String);

fn fail(what: impl std::fmt::Display, e: impl std::fmt::Display) -> MoveError {
    MoveError(format!("{what}: {e}"))
}

/// The two places of each folder. `models` is `None` when the person chose their own models
/// folder (`DN_MODELS_DIR`): that one is never moved.
#[derive(Clone, Debug)]
pub struct Places {
    pub old_data: PathBuf,
    pub new_data: PathBuf,
    pub models: Option<(PathBuf, PathBuf)>,
}

impl Places {
    /// The places on this computer, or `None` when it has no home folder.
    pub fn here(new_data: &Path) -> Option<Self> {
        // A data folder the person chose (a throwaway profile) is never filled from the old one.
        if std::env::var_os("ALMEND_DATA_DIR").is_some_and(|v| !v.is_empty()) {
            return None;
        }
        let old_data = dn_store::paths::app_data_dir(OLD_APP_ID)?;
        let models = if std::env::var_os("DN_MODELS_DIR").is_some() {
            None
        } else {
            let new = dn_models::download::default_models_dir();
            let base = new.parent()?.parent()?;
            Some((base.join("demios").join("models"), new))
        };
        Some(Self {
            old_data,
            new_data: new_data.to_path_buf(),
            models,
        })
    }
}

/// What was brought over, as the window says it and the file records it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    /// Files in the data folder (`0`: there was none to bring).
    pub data_files: u64,
    /// Files in the models folder.
    pub model_files: u64,
    /// Keys copied, by what they are (never the values).
    pub keys: Vec<String>,
    /// The window has said it.
    #[serde(default)]
    pub said: bool,
}

#[derive(Default)]
struct Counts {
    files: u64,
}

/// Copies `old` to `new`, which must not exist: beside it first, checked, then renamed.
/// `link`: hard-link files instead of copying them (for files that are never changed in
/// place), falling back to a copy where the file system can't link.
fn copy_tree(old: &Path, new: &Path, link: bool) -> Result<Counts, MoveError> {
    let (tmp, counts) = stage_tree(old, new, link)?;
    commit_tree(&tmp, new)?;
    Ok(counts)
}

/// The checked copy, still beside its place (`.name.moving`); [`commit_tree`] puts it there.
fn stage_tree(old: &Path, new: &Path, link: bool) -> Result<(PathBuf, Counts), MoveError> {
    let name = new
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| MoveError(format!("{} has no name", new.display())))?;
    let parent = new
        .parent()
        .ok_or_else(|| MoveError(format!("{} has no folder", new.display())))?;
    let tmp = parent.join(format!(".{name}.moving"));
    // A leftover of a start that stopped part way is ours: it is never the person's data.
    if tmp.exists() {
        fs::remove_dir_all(&tmp).map_err(|e| fail(tmp.display(), e))?;
    }
    fs::create_dir_all(parent).map_err(|e| fail(parent.display(), e))?;
    let done = copy_into(old, &tmp, link).and_then(|counts| {
        check(old, &tmp, link)?;
        Ok(counts)
    });
    match done {
        Ok(counts) => Ok((tmp, counts)),
        Err(e) => {
            let _ = fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}

fn commit_tree(tmp: &Path, new: &Path) -> Result<(), MoveError> {
    fs::rename(tmp, new).map_err(|e| fail(new.display(), e))
}

/// A download that isn't finished (its partial file, or its lock) is left in the old folder:
/// a linked copy would be appended to by the new app and change the old one too, and the new
/// app downloads it again. Only models (the linked copy) are filtered; data is copied whole.
fn unfinished(name: &std::ffi::OsStr, link: bool) -> bool {
    link && name.to_str().is_some_and(|n| {
        [".part", ".partial", ".incomplete", ".lock", ".tmp"]
            .iter()
            .any(|suffix| n.ends_with(suffix))
    })
}

fn copy_into(from: &Path, to: &Path, link: bool) -> Result<Counts, MoveError> {
    let mut counts = Counts::default();
    fs::create_dir_all(to).map_err(|e| fail(to.display(), e))?;
    for entry in fs::read_dir(from).map_err(|e| fail(from.display(), e))? {
        let entry = entry.map_err(|e| fail(from.display(), e))?;
        if unfinished(&entry.file_name(), link) {
            continue;
        }
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(|e| fail(src.display(), e))?;
        if kind.is_dir() {
            counts.files += copy_into(&src, &dst, link)?.files;
        } else if kind.is_file() {
            if !(link && fs::hard_link(&src, &dst).is_ok()) {
                fs::copy(&src, &dst).map_err(|e| fail(src.display(), e))?;
            }
            counts.files += 1;
        } else {
            // A link or another special file isn't followed out of the folder; it is left
            // where it was, and the check below says so if it matters.
            return Err(MoveError(format!(
                "{} is a link or a special file, which isn't copied. Remove or move it, then \
                 start Almend again",
                src.display()
            )));
        }
    }
    // A folder keeps the mode it had (the data is the person's alone where it was).
    fs::set_permissions(
        to,
        fs::metadata(from)
            .map_err(|e| fail(from.display(), e))?
            .permissions(),
    )
    .map_err(|e| fail(to.display(), e))?;
    Ok(counts)
}

/// The copy has the same files and sizes, and (unless linked) the same bytes.
fn check(old: &Path, new: &Path, linked: bool) -> Result<(), MoveError> {
    let mut seen = 0usize;
    for entry in fs::read_dir(old).map_err(|e| fail(old.display(), e))? {
        let entry = entry.map_err(|e| fail(old.display(), e))?;
        if unfinished(&entry.file_name(), linked) {
            continue;
        }
        let (src, dst) = (entry.path(), new.join(entry.file_name()));
        let kind = entry.file_type().map_err(|e| fail(src.display(), e))?;
        seen += 1;
        if kind.is_dir() {
            check(&src, &dst, linked)?;
            continue;
        }
        let (a, b) = (
            fs::metadata(&src).map_err(|e| fail(src.display(), e))?,
            fs::metadata(&dst).map_err(|e| fail(dst.display(), e))?,
        );
        if a.len() != b.len() || (!linked && !same_bytes(&src, &dst)?) {
            return Err(MoveError(format!(
                "the copy of {} doesn't match it",
                src.display()
            )));
        }
    }
    let copied = fs::read_dir(new)
        .map_err(|e| fail(new.display(), e))?
        .count();
    if copied != seen {
        return Err(MoveError(format!(
            "the copy of {} has {copied} entries, not {seen}",
            old.display()
        )));
    }
    Ok(())
}

fn same_bytes(a: &Path, b: &Path) -> Result<bool, MoveError> {
    let open = |p: &Path| fs::File::open(p).map_err(|e| fail(p.display(), e));
    let (mut fa, mut fb) = (open(a)?, open(b)?);
    let (mut x, mut y) = (vec![0u8; 64 * 1024], vec![0u8; 64 * 1024]);
    loop {
        let n = fa.read(&mut x).map_err(|e| fail(a.display(), e))?;
        if n == 0 {
            return Ok(fb.read(&mut y).map_err(|e| fail(b.display(), e))? == 0);
        }
        fb.read_exact(&mut y[..n])
            .map_err(|e| fail(b.display(), e))?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

/// Copies each key the old store has and the new one lacks, and reads it back. Returns the
/// ids it copied. An old store that can't be read is an error (the start says so): keys the
/// person can't use are worse than a start that waits.
pub fn copy_keys(
    old: &dyn SecretStore,
    new: &dyn SecretStore,
    ids: &[SecretId],
) -> Result<Vec<SecretId>, MoveError> {
    let mut copied = Vec::new();
    for id in ids {
        let key = |e: dn_secrets::SecretError| fail(format!("the key {}", id.account()), e);
        if new.get(id).map_err(key)?.is_some() {
            continue;
        }
        let Some(value) = old.get(id).map_err(key)? else {
            continue;
        };
        new.set(id, &value).map_err(key)?;
        match new.get(id).map_err(key)? {
            Some(back) if back.expose() == value.expose() => copied.push(id.clone()),
            _ => {
                return Err(MoveError(format!(
                    "the key {} didn't read back the same",
                    id.account()
                )));
            }
        }
    }
    Ok(copied)
}

/// The keys the first start can know before the database is open: the key to the database
/// itself (named in the copied `almend.keys`), the device keys, and one per provider.
pub fn first_key_ids(new_data: &Path) -> Vec<SecretId> {
    let mut ids = vec![
        dn_sync::identity::secret_id(),
        SecretId::device(crate::tool_review::TRUST_KEY_ID),
    ];
    if let Some(id) = fs::read(new_data.join(crate::data_key::KEYS_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v.get("keychain_id")?.as_str().map(str::to_owned))
    {
        ids.push(SecretId::device(format!("main-db.{id}")));
    }
    ids.extend(
        crate::models::PROVIDERS
            .iter()
            .map(|p| SecretId::provider(p.id)),
    );
    ids.push(SecretId::provider(crate::state::HF_TOKEN_PROVIDER_ID));
    ids
}

fn label(id: &SecretId) -> String {
    id.account()
}

/// An old folder somebody else could have written to isn't trusted: what is in it would be
/// opened as the person's own data, and what its settings name would be copied from the
/// keychain. It must belong to the person who owns the folder it sits in, and not be writable
/// by a group or others. Where the file system has no such modes (Windows) the folder's
/// place under the person's own profile is what is relied on.
#[cfg(unix)]
fn check_trusted(old: &Path) -> Result<(), MoveError> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(old).map_err(|e| fail(old.display(), e))?;
    let mine = old
        .parent()
        .map(|p| fs::metadata(p).map(|m| m.uid()))
        .transpose()
        .map_err(|e| fail(old.display(), e))?;
    if mine.is_some_and(|uid| uid != meta.uid()) || meta.mode() & 0o022 != 0 {
        return Err(MoveError(format!(
            "{} isn't owned by you alone (it belongs to someone else, or others can write to it), \
             so it isn't copied. Fix its owner and permissions (for example `chmod go-w`), then \
             start Almend again",
            old.display()
        )));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_trusted(_old: &Path) -> Result<(), MoveError> {
    Ok(())
}

/// Brings the earlier install over, if there is one and this folder is new. `None`: nothing
/// to do (this start isn't the first, or there was nothing to bring).
///
/// The data folder is put in its place last, after the models and the keys: a start that
/// stops part way finds no data folder, and does it all again. (A copy of the models, or
/// a key, already in place is left as it is.)
pub fn bring_over(
    places: &Places,
    old_keys: &dyn SecretStore,
    new_keys: &dyn SecretStore,
) -> Result<Option<Report>, MoveError> {
    if places.new_data.exists() || !places.old_data.is_dir() {
        return Ok(None);
    }
    check_trusted(&places.old_data)?;
    let (staged, counts) = stage_tree(&places.old_data, &places.new_data, false)?;
    let rest = (|| {
        let mut report = Report {
            data_files: counts.files,
            ..Report::default()
        };
        if let Some((old, new)) = &places.models
            && old.is_dir()
            && !new.exists()
        {
            check_trusted(old)?;
            report.model_files = copy_tree(old, new, true)?.files;
        }
        let copied = copy_keys(old_keys, new_keys, &first_key_ids(&staged))?;
        report.keys = copied.iter().map(label).collect();
        save(&staged, &report)?;
        Ok(report)
    })();
    match rest {
        Ok(report) => {
            commit_tree(&staged, &places.new_data)?;
            Ok(Some(report))
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&staged);
            Err(e)
        }
    }
}

/// Keys that need the open database to be known (tool servers, remote servers, add-ons):
/// copied the same way, and added to the report. Only a folder that was just brought over has
/// a report that isn't `said`.
pub fn bring_over_later_keys(
    data: &Path,
    old_keys: &dyn SecretStore,
    new_keys: &dyn SecretStore,
    ids: &[SecretId],
) -> Result<(), MoveError> {
    let Some(mut report) = load(data) else {
        return Ok(());
    };
    if report.said {
        return Ok(());
    }
    let copied = copy_keys(old_keys, new_keys, ids)?;
    report.keys.extend(copied.iter().map(label));
    save(data, &report)
}

pub fn load(data: &Path) -> Option<Report> {
    serde_json::from_slice(&fs::read(data.join(REPORT_FILE)).ok()?).ok()
}

fn save(data: &Path, report: &Report) -> Result<(), MoveError> {
    let path = data.join(REPORT_FILE);
    let bytes = serde_json::to_vec_pretty(report).map_err(|e| fail(path.display(), e))?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    std::io::Write::write_all(
        &mut options.open(&path).map_err(|e| fail(path.display(), e))?,
        &bytes,
    )
    .map_err(|e| fail(path.display(), e))
}

/// The report the window hasn't said yet; marks it said, so it is said once.
pub fn take_unsaid(data: &Path) -> Option<Report> {
    let mut report = load(data)?;
    if report.said {
        return None;
    }
    let out = report.clone();
    report.said = true;
    save(data, &report).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dn_secrets::{MemoryStore, Secret};

    struct Dir(PathBuf);
    impl Dir {
        fn new() -> Self {
            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let d = std::env::temp_dir().join(format!(
                "almend-old-install-{}-{}",
                std::process::id(),
                N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn places(d: &Dir) -> Places {
        Places {
            old_data: d.0.join("old"),
            new_data: d.0.join("new"),
            models: Some((d.0.join("old-models"), d.0.join("new-models"))),
        }
    }

    fn old_install(d: &Dir) {
        put(&d.0.join("old/almend.sqlite3"), b"database bytes");
        put(&d.0.join("old/files/a.txt"), b"a file");
        put(&d.0.join("old-models/hf/m.gguf"), b"model bytes");
    }

    fn id(name: &str) -> SecretId {
        SecretId::provider(name)
    }

    #[test]
    fn a_first_start_copies_the_data_and_the_models_and_leaves_the_old_ones_alone() {
        let d = Dir::new();
        old_install(&d);
        let (old, new) = (MemoryStore::new(), MemoryStore::new());
        let p = places(&d);
        let report = bring_over(&p, &old, &new).unwrap().unwrap();
        assert_eq!((report.data_files, report.model_files), (2, 1));
        assert_eq!(
            fs::read(d.0.join("new/almend.sqlite3")).unwrap(),
            b"database bytes"
        );
        assert_eq!(fs::read(d.0.join("new/files/a.txt")).unwrap(), b"a file");
        assert_eq!(
            fs::read(d.0.join("new-models/hf/m.gguf")).unwrap(),
            b"model bytes"
        );
        // The old ones are exactly as they were.
        assert_eq!(
            fs::read(d.0.join("old/almend.sqlite3")).unwrap(),
            b"database bytes"
        );
        assert!(d.0.join("old-models/hf/m.gguf").exists());
        // The folder isn't left half-made.
        assert!(!d.0.join(".new.moving").exists());
        // What was done is recorded.
        assert_eq!(load(&d.0.join("new")).unwrap().data_files, 2);
    }

    #[test]
    fn a_data_file_is_a_copy_and_not_a_link_to_the_old_one() {
        let d = Dir::new();
        old_install(&d);
        bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
        // The old app's database changes in place; the new one must not follow.
        fs::write(d.0.join("old/almend.sqlite3"), b"changed by the old app").unwrap();
        assert_eq!(
            fs::read(d.0.join("new/almend.sqlite3")).unwrap(),
            b"database bytes"
        );
    }

    #[test]
    fn it_runs_once_and_never_over_a_folder_that_exists() {
        let d = Dir::new();
        old_install(&d);
        let p = places(&d);
        let (old, new) = (MemoryStore::new(), MemoryStore::new());
        bring_over(&p, &old, &new).unwrap().unwrap();
        // The person works in the new app.
        fs::write(d.0.join("new/almend.sqlite3"), b"new work").unwrap();
        assert_eq!(bring_over(&p, &old, &new).unwrap(), None);
        assert_eq!(
            fs::read(d.0.join("new/almend.sqlite3")).unwrap(),
            b"new work"
        );
        // A new install with an old one never made: nothing to do, nothing created.
        let d2 = Dir::new();
        assert_eq!(bring_over(&places(&d2), &old, &new).unwrap(), None);
        assert!(!d2.0.join("new").exists());
    }

    #[test]
    fn an_unfinished_download_stays_behind_and_a_finished_model_is_linked() {
        let d = Dir::new();
        old_install(&d);
        put(&d.0.join("old-models/big.gguf.part"), b"half");
        put(&d.0.join("old-models/big.gguf.lock"), b"");
        put(&d.0.join("old-models/hf/x/y.gguf.part"), b"half");
        // The data folder is copied whole, whatever the names.
        put(&d.0.join("old/files/keep.part"), b"mine");
        let r = bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
        assert_eq!(r.model_files, 1);
        assert!(d.0.join("new-models/hf/m.gguf").exists());
        assert!(!d.0.join("new-models/big.gguf.part").exists());
        assert!(!d.0.join("new-models/big.gguf.lock").exists());
        assert!(!d.0.join("new-models/hf/x/y.gguf.part").exists());
        // Still there for the old app.
        assert!(d.0.join("old-models/big.gguf.part").exists());
        assert_eq!(fs::read(d.0.join("new/files/keep.part")).unwrap(), b"mine");
    }

    #[test]
    fn a_models_folder_that_exists_or_was_chosen_is_left_alone() {
        let d = Dir::new();
        old_install(&d);
        put(&d.0.join("new-models/mine.gguf"), b"mine");
        let r = bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
        assert_eq!(r.model_files, 0);
        assert!(!d.0.join("new-models/hf").exists());

        let d = Dir::new();
        old_install(&d);
        let mut p = places(&d);
        p.models = None;
        let r = bring_over(&p, &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
        assert_eq!(r.model_files, 0);
        assert!(!d.0.join("new-models").exists());
    }

    #[test]
    fn a_copy_that_cannot_be_checked_fails_and_leaves_nothing_in_its_place() {
        let d = Dir::new();
        old_install(&d);
        // A link inside the old folder isn't followed or silently skipped.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hosts", d.0.join("old/link")).unwrap();
            let Err(e) = bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new()) else {
                panic!("a link must fail the copy");
            };
            assert!(e.0.contains("link"), "{e}");
            assert!(!d.0.join("new").exists());
            assert!(!d.0.join(".new.moving").exists());
            assert!(d.0.join("old/almend.sqlite3").exists());
        }
        // A leftover of a stopped start is cleared and the copy then succeeds.
        let d = Dir::new();
        old_install(&d);
        put(&d.0.join(".new.moving/stale"), b"x");
        bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
        assert!(!d.0.join("new/stale").exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_old_folder_others_can_write_to_is_refused_and_nothing_is_made() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new();
        old_install(&d);
        fs::set_permissions(d.0.join("old"), fs::Permissions::from_mode(0o777)).unwrap();
        let Err(e) = bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new()) else {
            panic!("a folder others can write to must be refused");
        };
        assert!(e.0.contains("chmod go-w"), "{e}");
        assert!(!d.0.join("new").exists() && !d.0.join(".new.moving").exists());
        fs::set_permissions(d.0.join("old"), fs::Permissions::from_mode(0o755)).unwrap();
        bring_over(&places(&d), &MemoryStore::new(), &MemoryStore::new())
            .unwrap()
            .unwrap();
    }

    #[test]
    fn a_start_that_fails_after_the_data_was_staged_leaves_no_data_folder_and_runs_again() {
        let d = Dir::new();
        old_install(&d);
        put(
            &d.0.join("old/almend.keys"),
            br#"{"version":1,"keychain_id":"abc","database_id":"x","keychain":""}"#,
        );
        let main_db = SecretId::device("main-db.abc");
        let old = MemoryStore::with([(main_db.clone(), Secret::new("wrap"))]);
        // The new store refuses to keep keys: the start fails with the reason.
        struct Refusing;
        impl SecretStore for Refusing {
            fn get(&self, _: &SecretId) -> Result<Option<Secret>, dn_secrets::SecretError> {
                Ok(None)
            }
            fn set(&self, _: &SecretId, _: &Secret) -> Result<(), dn_secrets::SecretError> {
                Err(dn_secrets::SecretError::Denied(
                    "the keychain said no".into(),
                ))
            }
            fn delete(&self, _: &SecretId) -> Result<bool, dn_secrets::SecretError> {
                Ok(false)
            }
        }
        let Err(e) = bring_over(&places(&d), &old, &Refusing) else {
            panic!("a key that can't be kept must fail the start");
        };
        assert!(e.0.contains("keychain said no"), "{e}");
        assert!(!d.0.join("new").exists(), "no half-made data folder");
        assert!(!d.0.join(".new.moving").exists());
        assert!(d.0.join("old/almend.keys").exists());
        // The models that were put in place stay, and the next start does the rest.
        let new = MemoryStore::new();
        let r = bring_over(&places(&d), &old, &new).unwrap().unwrap();
        assert!(r.keys.contains(&main_db.account()));
        assert_eq!(new.get(&main_db).unwrap().unwrap().expose(), "wrap");
        assert!(d.0.join("new/almend.keys").exists());
    }

    #[test]
    fn the_check_catches_a_copy_that_differs() {
        let d = Dir::new();
        put(&d.0.join("a/f"), b"same size 1");
        put(&d.0.join("b/f"), b"same size 2");
        assert!(check(&d.0.join("a"), &d.0.join("b"), false).is_err());
        put(&d.0.join("b/f"), b"short");
        assert!(check(&d.0.join("a"), &d.0.join("b"), true).is_err());
        put(&d.0.join("b/f"), b"same size 1");
        check(&d.0.join("a"), &d.0.join("b"), false).unwrap();
        put(&d.0.join("b/extra"), b"x");
        assert!(check(&d.0.join("a"), &d.0.join("b"), false).is_err());
    }

    #[test]
    fn keys_are_copied_once_read_back_and_never_written_over() {
        let old = MemoryStore::with([
            (id("anthropic"), Secret::new("old-a")),
            (id("openai"), Secret::new("old-o")),
        ]);
        let new = MemoryStore::with([(id("openai"), Secret::new("already-here"))]);
        let ids = [id("anthropic"), id("openai"), id("missing")];
        let copied = copy_keys(&old, &new, &ids).unwrap();
        assert_eq!(copied, vec![id("anthropic")]);
        assert_eq!(
            new.get(&id("anthropic")).unwrap().unwrap().expose(),
            "old-a"
        );
        assert_eq!(
            new.get(&id("openai")).unwrap().unwrap().expose(),
            "already-here"
        );
        assert_eq!(new.get(&id("missing")).unwrap(), None);
        // The old store still has everything.
        assert!(old.get(&id("openai")).unwrap().is_some());
        // A second run copies nothing.
        assert!(copy_keys(&old, &new, &ids).unwrap().is_empty());
    }

    #[test]
    fn the_database_key_named_in_the_copied_keys_file_comes_with_it() {
        let d = Dir::new();
        old_install(&d);
        put(
            &d.0.join("old/almend.keys"),
            br#"{"version":1,"keychain_id":"abc123","database_id":"x","keychain":""}"#,
        );
        let main_db = SecretId::device("main-db.abc123");
        let old = MemoryStore::with([
            (main_db.clone(), Secret::new("wrapping-key")),
            (id("anthropic"), Secret::new("old-a")),
        ]);
        let new = MemoryStore::new();
        let r = bring_over(&places(&d), &old, &new).unwrap().unwrap();
        assert!(r.keys.contains(&main_db.account()), "{:?}", r.keys);
        assert_eq!(new.get(&main_db).unwrap().unwrap().expose(), "wrapping-key");
        // The report names what was copied, never a value.
        let saved = fs::read_to_string(d.0.join("new").join(REPORT_FILE)).unwrap();
        assert!(!saved.contains("wrapping-key") && !saved.contains("old-a"));
    }

    #[test]
    fn the_later_keys_are_added_to_the_report_and_it_is_said_once() {
        let d = Dir::new();
        old_install(&d);
        let (old, new) = (MemoryStore::new(), MemoryStore::new());
        let p = places(&d);
        bring_over(&p, &old, &new).unwrap().unwrap();
        old.set(&SecretId::mcp("mcp.gh"), &Secret::new("tok"))
            .unwrap();
        bring_over_later_keys(&p.new_data, &old, &new, &[SecretId::mcp("mcp.gh")]).unwrap();
        assert!(new.get(&SecretId::mcp("mcp.gh")).unwrap().is_some());

        let said = take_unsaid(&p.new_data).unwrap();
        assert_eq!(said.keys, vec![SecretId::mcp("mcp.gh").account()]);
        assert_eq!(take_unsaid(&p.new_data), None);
        // After it was said, later keys aren't brought over again.
        old.set(&SecretId::mcp("mcp.two"), &Secret::new("t2"))
            .unwrap();
        bring_over_later_keys(&p.new_data, &old, &new, &[SecretId::mcp("mcp.two")]).unwrap();
        assert_eq!(new.get(&SecretId::mcp("mcp.two")).unwrap(), None);
    }
}
