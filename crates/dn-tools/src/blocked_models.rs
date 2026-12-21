//! The list of models Almend won't run (#1248), as a build ships it: the signed JSON, the
//! key it is checked with, and the refusal every binary that loads a model applies (the
//! app, the command line and the Node). The parse and the matching are `dn_models::denylist`.
//! A list that doesn't check out blocks nothing and says so; there is no unsigned fallback.

use dn_models::denylist::{Denylist, parse};
use serde::Serialize;

// ---- the shipped list: key, signature and the check, for every binary that loads a model

#[cfg(all(feature = "test-key", not(debug_assertions)))]
compile_error!("the `test-key` feature trusts a throwaway key: debug builds only");

const SHIPPED: &[u8] = include_bytes!("../../../apps/desktop/models/denylist.json");
#[cfg(not(feature = "test-key"))]
const SHIPPED_SIG: &str = include_str!("../../../apps/desktop/models/denylist.json.sig");
/// The owner's public key (64 hex digits), empty until the owner makes one
/// (`scripts/models/denylist.mjs new-key`).
#[cfg(not(feature = "test-key"))]
const RELEASE_PUBLIC_KEY: &str = include_str!("../../../apps/desktop/models/denylist.pub");
#[cfg(any(test, feature = "test-key"))]
const TEST_PUBLIC_KEY: &str = include_str!("../../../apps/desktop/models/test-key.pub");
#[cfg(any(test, feature = "test-key"))]
const SHIPPED_TEST_SIG: &str = include_str!("../../../apps/desktop/models/denylist.json.test-sig");

/// What a build knows about blocked models.
#[derive(Clone, Debug)]
pub enum Status {
    /// The list checked out.
    Active(Denylist),
    /// The owner has no key yet: nothing is blocked, and the Models page says so.
    NoKey,
    /// The shipped list failed its check or can't be read: nothing is blocked on a guess,
    /// and the Models page says so.
    Invalid(String),
}

/// What the Models page shows about the list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatusView {
    /// `active`, `no_key` or `invalid`.
    pub state: &'static str,
    /// The day the list was issued (active only).
    pub issued: Option<String>,
    /// More than 30 days old (active only).
    pub stale: bool,
    /// Why it can't be used (invalid only).
    pub message: Option<String>,
}

fn parse_key_(s: &str) -> Result<Option<[u8; 32]>, String> {
    crate::catalogue::parse_public_key(s).map_err(|e| e.to_string())
}

fn verify(bytes: &[u8], sig: &str, key: &[u8; 32]) -> Result<(), String> {
    crate::catalogue::verify(bytes, sig, key)
        .map_err(|_| "its signature doesn't check out".to_string())
}

/// Reads `bytes` if `sig` checks out with `key` (`None`: the owner has no key yet).
fn check(bytes: &[u8], key: Result<Option<[u8; 32]>, String>, sig: &str) -> Status {
    let key = match key {
        Ok(Some(k)) => k,
        Ok(None) => return Status::NoKey,
        Err(e) => return Status::Invalid(e),
    };
    if let Err(e) = verify(bytes, sig, &key) {
        return Status::Invalid(e);
    }
    match parse(bytes) {
        Ok(l) => Status::Active(l),
        Err(e) => Status::Invalid(e.to_string()),
    }
}

/// The list this build ships, checked with the key it trusts.
pub fn shipped() -> Status {
    #[cfg(feature = "test-key")]
    {
        check(SHIPPED, parse_key_(TEST_PUBLIC_KEY), SHIPPED_TEST_SIG)
    }
    #[cfg(not(feature = "test-key"))]
    {
        check(SHIPPED, parse_key_(RELEASE_PUBLIC_KEY), SHIPPED_SIG)
    }
}

impl Status {
    pub fn list(&self) -> Option<&Denylist> {
        match self {
            Self::Active(l) => Some(l),
            _ => None,
        }
    }

    pub fn view(&self, today: &str) -> StatusView {
        match self {
            Self::Active(l) => StatusView {
                state: "active",
                issued: Some(l.issued.clone()),
                stale: l.is_stale(today),
                message: None,
            },
            Self::NoKey => StatusView {
                state: "no_key",
                issued: None,
                stale: false,
                message: None,
            },
            Self::Invalid(m) => StatusView {
                state: "invalid",
                issued: None,
                stale: false,
                message: Some(m.clone()),
            },
        }
    }

    /// Refuses a model the list blocks. `file_sha256` when known; without it only whole-repo
    /// entries match.
    pub fn refuse(&self, repo: &str, file_sha256: Option<&str>) -> Result<(), String> {
        match self.list().and_then(|l| l.blocking(repo, file_sha256)) {
            Some(b) => Err(format!(
                "{repo} is on Almend's list of blocked models: {}",
                b.reason
            )),
            None => Ok(()),
        }
    }

    /// Refuses a model file by where it is and what it is, for the command line and the Node,
    /// which load by path. The repo comes from the file's place (a catalogue file name, a
    /// Hub download folder `hf/<owner>--<name>`, a Hugging Face cache folder
    /// `models--<owner>--<name>`); the file's hash is read only when the list has a
    /// file-level entry.
    pub fn refuse_path(&self, path: &std::path::Path) -> Result<(), String> {
        let Some(list) = self.list() else {
            return Ok(());
        };
        if let Some(repo) = repo_of_path(path) {
            self.refuse(&repo, None)?;
        }
        if list.entries.iter().any(|e| e.file_sha256.is_some()) {
            let sha = dn_models::check::sha256_file(path, |_| {})
                .map_err(|e| format!("{}: can't be read to check it: {e}", path.display()))?;
            let repo = repo_of_path(path).unwrap_or_default();
            self.refuse(&repo, Some(&sha))?;
            // A file entry names its repo; the same bytes under another name are the same file.
            if let Some(b) = list.entries.iter().find(|e| {
                e.file_sha256
                    .as_deref()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&sha))
            }) {
                return Err(format!(
                    "{} is on Almend's list of blocked models: {}",
                    b.repo, b.reason
                ));
            }
        }
        Ok(())
    }
}

/// The Hugging Face repo a model file belongs to, from where it is.
pub fn repo_of_path(path: &std::path::Path) -> Option<String> {
    for c in path.components() {
        let name = c.as_os_str().to_string_lossy();
        if let Some(rest) = name.strip_prefix("models--") {
            let (owner, repo) = rest.split_once("--")?;
            return Some(format!("{owner}/{repo}"));
        }
    }
    let comps: Vec<_> = path.components().collect();
    for w in comps.windows(2) {
        if w[0].as_os_str() == "hf" {
            let name = w[1].as_os_str().to_string_lossy();
            if let Some((owner, repo)) = name.split_once("--") {
                return Some(format!("{owner}/{repo}"));
            }
        }
    }
    let file = path.file_name()?.to_string_lossy();
    dn_models::catalog::Catalog::builtin()
        .models
        .iter()
        .find(|e| e.file == file)
        .map(|e| e.repo.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(entries: &str) -> Vec<u8> {
        format!(r#"{{"format":1,"serial":3,"issued":"2026-12-20","entries":[{entries}]}}"#)
            .into_bytes()
    }

    fn active(entries: &str) -> Status {
        Status::Active(parse(&list(entries)).unwrap())
    }

    #[test]
    fn the_shipped_list_checks_out_with_the_test_key() {
        // Fails after an edit to denylist.json until `node scripts/models/denylist.mjs sign --test`.
        let s = check(SHIPPED, parse_key_(TEST_PUBLIC_KEY), SHIPPED_TEST_SIG);
        assert!(matches!(s, Status::Active(_)), "{s:?}");
    }

    #[test]
    fn a_list_changed_after_signing_blocks_nothing_and_says_so() {
        let mut edited = SHIPPED.to_vec();
        edited.push(b' ');
        let s = check(&edited, parse_key_(TEST_PUBLIC_KEY), SHIPPED_TEST_SIG);
        assert!(matches!(s, Status::Invalid(m) if m.contains("signature")));
        assert!(matches!(
            check(SHIPPED, parse_key_(TEST_PUBLIC_KEY), "zz"),
            Status::Invalid(_)
        ));
        let other = Ok(Some([7u8; 32]));
        assert!(matches!(
            check(SHIPPED, other, SHIPPED_TEST_SIG),
            Status::Invalid(_)
        ));
    }

    #[test]
    fn no_key_yet_is_its_own_state_and_a_garbled_key_is_an_error() {
        assert!(matches!(
            check(SHIPPED, parse_key_("  \n"), ""),
            Status::NoKey
        ));
        assert!(matches!(
            check(SHIPPED, parse_key_("abc"), ""),
            Status::Invalid(_)
        ));
    }

    #[test]
    fn the_release_key_file_is_empty_or_a_key() {
        #[cfg(not(feature = "test-key"))]
        assert!(parse_key_(RELEASE_PUBLIC_KEY).is_ok());
    }

    #[test]
    fn the_view_says_stale_after_thirty_days() {
        let s = active("");
        assert!(!s.view("2026-12-20").stale);
        let v = s.view("2027-03-01");
        assert!(v.stale && v.state == "active");
        assert_eq!(Status::NoKey.view("2027-03-01").state, "no_key");
    }

    #[test]
    fn a_path_is_matched_by_where_it_is() {
        let s = active(r#"{"repo":"Evil/Model-GGUF","reason":"Known bad.","listed":"2026-12-01"}"#);
        let blocked = [
            "/m/hf/Evil--Model-GGUF/Q4/x.gguf",
            "/c/hub/models--Evil--Model-GGUF/snapshots/abc/x.gguf",
        ];
        for p in blocked {
            assert!(
                s.refuse_path(std::path::Path::new(p))
                    .is_err_and(|e| e.contains("Known bad")),
                "{p}"
            );
        }
        assert!(
            s.refuse_path(std::path::Path::new("/m/hf/Good--Model/x.gguf"))
                .is_ok()
        );
        assert!(
            Status::NoKey
                .refuse_path(std::path::Path::new("/m/hf/Evil--Model-GGUF/x.gguf"))
                .is_ok()
        );
        let c = &dn_models::catalog::Catalog::builtin().models[0];
        let by_name = active(&format!(
            r#"{{"repo":"{}","reason":"Known bad.","listed":"2026-12-01"}}"#,
            c.repo
        ));
        assert!(
            by_name
                .refuse_path(std::path::Path::new(&format!("/anywhere/{}", c.file)))
                .is_err()
        );
    }

    #[test]
    fn a_file_entry_blocks_the_same_bytes_under_any_name() {
        let dir = std::env::temp_dir().join(format!("dn-deny-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("renamed.gguf");
        std::fs::write(&f, b"bad weights").unwrap();
        let sha = dn_models::check::sha256_file(&f, |_| {}).unwrap();
        let s = active(&format!(
            r#"{{"repo":"a/b","file_sha256":"{sha}","reason":"One bad file.","listed":"2026-12-01"}}"#
        ));
        assert!(s.refuse_path(&f).is_err_and(|e| e.contains("One bad file")));
        std::fs::write(&f, b"fine weights").unwrap();
        assert!(s.refuse_path(&f).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
